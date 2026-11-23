using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Momentia.Diagnostics;

internal static class NativeLaunch
{
    internal static void Run(ProcessStartInfo child, int sequence)
    {
        const uint CreateNoWindowUnicodeEnvironment = 0x08000400;
        const uint UseStandardHandles = 0x100;
        string block = string.Join('\0', child.Environment.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase)
            .Select(pair => pair.Key + "=" + pair.Value)) + '\0';
        nint environment = Marshal.StringToHGlobalUni(block);
        var handles = new List<nint>();
        var startup = new StartupInfo { Size = (uint)Marshal.SizeOf<StartupInfo>(), Flags = UseStandardHandles };
        try
        {
            using (ModeTimeline.Begin($"native-pipe-prep-{sequence}"))
            {
                startup.StdIn = Pipe(true);
                startup.StdOut = Pipe(false);
                startup.StdErr = Pipe(false);
            }
            StringBuilder command = new($"\"{child.FileName}\"");
            ProcessInfo process;
            using (ModeTimeline.Begin($"host-CreateProcessW-{sequence}"))
            {
                if (!CreateProcessW(null, command, 0, 0, true, CreateNoWindowUnicodeEnvironment, environment,
                        child.WorkingDirectory, ref startup, out process))
                    throw new InvalidOperationException($"CreateProcessW failed ({Marshal.GetLastPInvokeError()}).");
            }
            handles.Add(process.Thread);
            handles.Add(process.Process);
            using (ModeTimeline.Begin($"child-wait-close-{sequence}"))
            {
                if (WaitForSingleObject(process.Process, 4000) != 0 ||
                    !GetExitCodeProcess(process.Process, out uint code) || code != 0)
                    throw new InvalidOperationException("The synthetic child did not close normally.");
            }
        }
        finally
        {
            foreach (nint handle in handles) _ = CloseHandle(handle);
            Marshal.FreeHGlobal(environment);
        }

        nint Pipe(bool childReads)
        {
            var security = new Security { Length = (uint)Marshal.SizeOf<Security>(), Inherit = 1 };
            if (!CreatePipe(out nint read, out nint write, ref security, 0))
                throw new InvalidOperationException("CreatePipe failed.");
            handles.Add(read);
            handles.Add(write);
            const uint HandleFlagInherit = 1;
            if (!SetHandleInformation(childReads ? write : read, HandleFlagInherit, 0))
                throw new InvalidOperationException("SetHandleInformation failed.");
            return childReads ? read : write;
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Security { public uint Length; public nint Descriptor; public int Inherit; }

    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfo
    {
        public uint Size;
        public nint Reserved, Desktop, Title;
        public uint X, Y, XSize, YSize, XChars, YChars, Fill, Flags;
        public ushort Show, ReservedSize;
        public nint ReservedBytes;
        public nint StdIn, StdOut, StdErr;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInfo { public nint Process, Thread; public uint ProcessId, ThreadId; }

    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern bool CreatePipe(out nint read, out nint write, ref Security attributes, uint size);
    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern bool SetHandleInformation(nint handle, uint mask, uint flags);
    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern bool CloseHandle(nint handle);
    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern bool GetExitCodeProcess(nint handle, out uint code);
    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern uint WaitForSingleObject(nint handle, uint timeout);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool CreateProcessW(string? application, StringBuilder command, nint processSecurity,
        nint threadSecurity, bool inherit, uint flags, nint environment, string directory,
        ref StartupInfo startup, out ProcessInfo process);
}
