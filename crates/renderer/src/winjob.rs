use std::{
    ffi::{OsStr, OsString, c_void},
    fs::File,
    io::{self, Read},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::SECURITY_ATTRIBUTES,
    System::{
        JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::CreatePipe,
        SystemInformation::GetWindowsDirectoryW,
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

use crate::{Error, Phase, winfs::wide};
use momentia_windows_privacy::{DumpEnvironment, Image, check_local_dumps};

pub(crate) struct Runner<'a> {
    pub cancel: &'a AtomicBool,
    pub deadline: Instant,
}

impl Runner<'_> {
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(Error::TimedOut)
        } else {
            Ok(())
        }
    }

    pub(crate) fn run(
        &self,
        exe: &Path,
        work: &Path,
        args: &[&str],
        phase: Phase,
        limit: usize,
        mut tick: impl FnMut(),
    ) -> Result<Vec<u8>, Error> {
        self.check()?;
        let job = job_object()?;
        let (stdout, stdout_write) = pipe()?;
        let (stderr, stderr_write) = pipe()?;
        let stdin = File::open("NUL")?;
        succeeded(unsafe {
            SetHandleInformation(
                stdin.as_raw_handle(),
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        })?;

        let process = spawn(
            exe,
            work,
            args,
            job.as_raw_handle(),
            [
                stdin.as_raw_handle(),
                stdout_write.as_raw_handle(),
                stderr_write.as_raw_handle(),
            ],
        )?;
        drop((stdin, stdout_write, stderr_write));
        thread::scope(|scope| {
            // Keep both pipes drained even when data is discarded or a bound is hit.
            let output = scope.spawn(move || drain(File::from(stdout), limit));
            let errors = scope.spawn(move || drain(File::from(stderr), 0));
            tick();
            let status = self.wait(&process, &mut tick);
            if status.is_err() {
                unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
            }
            // Terminate any descendants that still hold either pipe before joining.
            drop(job);

            let output = output.join().map_err(|_| Error::Runner)?;
            errors.join().map_err(|_| Error::Runner)??;
            let status = status?;
            let (bytes, exceeded) = output?;
            if status != 0 {
                return Err(Error::EncoderExit { phase, status });
            }
            if exceeded && limit != 0 {
                return Err(Error::InvalidVideo);
            }
            Ok(bytes)
        })
    }

    /// As `run`, but the child reads its standard input from `feed`, which
    /// runs on its own thread. A failed feed stops the child; a child that
    /// stops early makes the feed's next write fail.
    pub(crate) fn run_with_input(
        &self,
        exe: &Path,
        work: &Path,
        args: &[&str],
        phase: Phase,
        mut tick: impl FnMut(),
        feed: impl FnOnce(&mut File) -> Result<(), Error> + Send,
    ) -> Result<(), Error> {
        self.check()?;
        let job = job_object()?;
        let (stdin_read, stdin_write) = input_pipe()?;
        let (stdout, stdout_write) = pipe()?;
        let (stderr, stderr_write) = pipe()?;
        let process = spawn(
            exe,
            work,
            args,
            job.as_raw_handle(),
            [
                stdin_read.as_raw_handle(),
                stdout_write.as_raw_handle(),
                stderr_write.as_raw_handle(),
            ],
        )?;
        drop((stdin_read, stdout_write, stderr_write));
        // The job handle outlives the feeder: it is joined before `job` drops.
        let job_handle = job.as_raw_handle() as usize;
        thread::scope(|scope| {
            let output = scope.spawn(move || drain(File::from(stdout), 0));
            let errors = scope.spawn(move || drain(File::from(stderr), 0));
            let feeder = scope.spawn(move || {
                let mut input = File::from(stdin_write);
                let fed = feed(&mut input);
                if fed.is_err() {
                    unsafe { TerminateJobObject(job_handle as HANDLE, 1) };
                }
                drop(input);
                fed
            });
            tick();
            let status = self.wait(&process, &mut tick);
            if status.is_err() {
                unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
            }
            let fed = feeder.join().map_err(|_| Error::Runner)?;
            drop(job);
            output.join().map_err(|_| Error::Runner)??;
            errors.join().map_err(|_| Error::Runner)??;
            let status = status?;
            match fed {
                // The feed's own failure explains a child stopped on purpose.
                Err(error) if !matches!(error, Error::Io(_)) => Err(error),
                _ if status != 0 => Err(Error::EncoderExit { phase, status }),
                Err(error) => Err(error),
                Ok(()) => Ok(()),
            }
        })
    }

    fn wait(&self, process: &OwnedHandle, tick: &mut impl FnMut()) -> Result<u32, Error> {
        loop {
            self.check()?;
            match unsafe { WaitForSingleObject(process.as_raw_handle(), 40) } {
                WAIT_OBJECT_0 => {
                    let mut exit = 0;
                    succeeded(unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut exit) })?;
                    tick();
                    return Ok(exit);
                }
                WAIT_TIMEOUT => tick(),
                _ => return Err(io::Error::last_os_error().into()),
            }
        }
    }
}

fn drain(mut read: File, limit: usize) -> Result<(Vec<u8>, bool), Error> {
    let mut bytes = Vec::new();
    let mut exceeded = false;
    let mut buf = [0; 8192];
    loop {
        let count = read.read(&mut buf)?;
        if count == 0 {
            return Ok((bytes, exceeded));
        }
        let retained = count.min(limit - bytes.len());
        bytes.extend_from_slice(&buf[..retained]);
        exceeded |= retained < count;
    }
}

fn job_object() -> Result<OwnedHandle, Error> {
    let raw = unsafe { CreateJobObjectW(null(), null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut config = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    config.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    succeeded(unsafe {
        SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&config as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&config) as u32,
        )
    })?;
    Ok(handle)
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), Error> {
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let (mut read, mut write) = (null_mut(), null_mut());
    succeeded(unsafe { CreatePipe(&mut read, &mut write, &security, 0) })?;
    let (reader, writer) = unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    };
    succeeded(unsafe { SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0) })?;
    Ok((reader, writer))
}

/// A pipe whose read end the child inherits as standard input.
fn input_pipe() -> Result<(OwnedHandle, OwnedHandle), Error> {
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let (mut read, mut write) = (null_mut(), null_mut());
    succeeded(unsafe { CreatePipe(&mut read, &mut write, &security, 1 << 20) })?;
    let (reader, writer) = unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    };
    succeeded(unsafe { SetHandleInformation(write, HANDLE_FLAG_INHERIT, 0) })?;
    Ok((reader, writer))
}

struct AttributeList {
    buffer: Vec<usize>,
}

impl AttributeList {
    fn new() -> Result<Self, Error> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut buffer = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
        succeeded(unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 2, 0, &mut bytes)
        })?;
        Ok(Self { buffer })
    }

    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr().cast()
    }

    fn handles(&mut self, attribute: u32, handles: &[HANDLE]) -> Result<(), Error> {
        succeeded(unsafe {
            UpdateProcThreadAttribute(
                self.ptr(),
                0,
                attribute as usize,
                handles.as_ptr().cast::<c_void>(),
                size_of_val(handles),
                null_mut(),
                null_mut(),
            )
        })
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.ptr()) };
    }
}

fn spawn(
    exe: &Path,
    work: &Path,
    args: &[&str],
    job: HANDLE,
    stdio: [HANDLE; 3],
) -> Result<OwnedHandle, Error> {
    let image = [Image::Ffmpeg, Image::Ffprobe]
        .into_iter()
        .find(|image| {
            exe.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(image.name()))
        })
        .ok_or(Error::Runner)?;
    let folders = check_local_dumps(image).map_err(|_| Error::DumpPolicy)?;
    // Every argument besides argv[0] is a single ASCII token constructed internally.
    if args.iter().any(|value| {
        value.is_empty()
            || value
                .bytes()
                .any(|byte| !byte.is_ascii_graphic() || byte == b'"')
    }) {
        return Err(Error::Runner);
    }
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push("\"");
    for arg in args {
        command.push(" ");
        command.push(arg);
    }
    let mut cmd = wide(&command);
    let exe = wide(exe.as_os_str());
    let cwd = wide(work.as_os_str());
    let mut environment = local_environment(work, &folders)?;

    let jobs = [job];
    let mut attributes = AttributeList::new()?;
    attributes.handles(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
    attributes.handles(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &stdio)?;

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    [
        startup.StartupInfo.hStdInput,
        startup.StartupInfo.hStdOutput,
        startup.StartupInfo.hStdError,
    ] = stdio;
    startup.lpAttributeList = attributes.ptr();
    let mut process = PROCESS_INFORMATION::default();

    // Attach the Job Object right at process creation. Do not allow the child
    // to execute outside of it, including when assignment is forbidden by the host.
    succeeded(unsafe {
        CreateProcessW(
            exe.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_mut_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut process,
        )
    })?;
    let _thread = unsafe { OwnedHandle::from_raw_handle(process.hThread) };
    Ok(unsafe { OwnedHandle::from_raw_handle(process.hProcess) })
}

fn local_environment(work: &Path, folders: &DumpEnvironment) -> Result<Vec<u16>, Error> {
    let mut buffer = [0; 32768];
    let count = unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if count == 0 || count as usize >= buffer.len() {
        return Err(Error::Runner);
    }
    let windows = PathBuf::from(OsString::from_wide(&buffer[..count as usize]));
    let system = windows.join("System32");
    let mut environment = Vec::new();
    for (key, value) in [
        ("LOCALAPPDATA=", folders.local_app_data.as_os_str()),
        ("PATH=", system.as_os_str()),
        ("SystemRoot=", windows.as_os_str()),
        ("TEMP=", work.as_os_str()),
        ("TMP=", work.as_os_str()),
        ("USERPROFILE=", folders.user_profile.as_os_str()),
        ("WINDIR=", windows.as_os_str()),
    ] {
        environment.extend(OsStr::new(key).encode_wide());
        environment.extend(value.encode_wide());
        environment.push(0);
    }
    environment.push(0);
    Ok(environment)
}

fn succeeded(result: i32) -> Result<(), Error> {
    if result == 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
