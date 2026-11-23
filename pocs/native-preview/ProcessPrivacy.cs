using System.IO;
using System.Runtime.InteropServices;
using System.Security;
using Microsoft.Win32;

namespace Momentia.NativePreview;

internal static class ProcessPrivacy
{
    private const uint FailCriticalErrors = 0x0001;
    private const uint NoGpFaultErrorBox = 0x0002;
    private const uint RequiredErrorMode = FailCriticalErrors | NoGpFaultErrorBox;
    private const string LocalDumpsKey = @"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps";
    private const string DumpFolderValue = "DumpFolder";

    internal static bool TryApply(string executableName, bool requireInherited, bool testRejectRemoteDestination)
    {
        uint inherited = GetErrorMode();
        SetErrorMode(inherited | RequiredErrorMode);
        bool errorModeApplied = (GetErrorMode() & RequiredErrorMode) == RequiredErrorMode;
        bool inheritanceVerified = !requireInherited || (inherited & RequiredErrorMode) == RequiredErrorMode;
        return errorModeApplied && inheritanceVerified && ValidateDumpDestination(executableName, testRejectRemoteDestination);
    }

    internal static bool TryRunNativeDialog<T>(string executableName, Func<T> show, out T result,
        bool testRejectRemoteDestination = false)
    {
        result = default!;
        uint previous = GetErrorMode();
        if ((previous & RequiredErrorMode) != RequiredErrorMode ||
            !ValidateDumpDestination(executableName, testRejectRemoteDestination))
        {
            return false;
        }

        try
        {
            result = show();
        }
        finally
        {
            // Windows file dialogs can replace the process-wide error mode.
            SetErrorMode(GetErrorMode() | previous);
        }

        if (ValidateDumpDestination(executableName, testRejectRemoteDestination) && (GetErrorMode() & previous) == previous)
        {
            return true;
        }
        result = default!;
        return false;
    }

    private static bool ValidateDumpDestination(string executableName, bool testRejectRemoteDestination)
    {
        try
        {
            string localProfile = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (localProfile.Length == 0)
            {
                return false;
            }

            // LocalDumps is independent of WER reporting. Read only global and this exe's
            // destination values. The absence of an override means the default user-local path.
            using var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64);
            using var global = machine.OpenSubKey(LocalDumpsKey, writable: false);
            using var app = global?.OpenSubKey(executableName, writable: false);
            const RegistryValueOptions RawValue = RegistryValueOptions.DoNotExpandEnvironmentNames;
            object? configured = testRejectRemoteDestination
                ? @"\\invalid.invalid\synthetic-dump"
                : app?.GetValue(DumpFolderValue, null, RawValue) ?? global?.GetValue(DumpFolderValue, null, RawValue);
            return configured switch
            {
                null => IsUserLocalDumpPath(Path.Combine(localProfile, "CrashDumps"), localProfile),
                string raw => IsUserLocalDumpPath(Environment.ExpandEnvironmentVariables(raw.Replace("%LOCALAPPDATA%", localProfile, StringComparison.OrdinalIgnoreCase)), localProfile),
                _ => false,
            };
        }
        catch (Exception error) when (error is UnauthorizedAccessException or SecurityException or IOException or ArgumentException)
        {
            return false;
        }
    }

    private static bool IsUserLocalDumpPath(string destination, string localProfile)
    {
        if (!Path.IsPathFullyQualified(destination) || Path.GetPathRoot(destination) is not { Length: 3 } root ||
            root[1] != ':' || new DriveInfo(root).DriveType != DriveType.Fixed)
        {
            return false;
        }

        string path = Path.GetFullPath(destination);
        if (OutsideDirectory(path, localProfile))
        {
            return false;
        }
        foreach (string name in new[] { "OneDrive", "OneDriveCommercial", "OneDriveConsumer" })
        {
            string? synchronized = Environment.GetEnvironmentVariable(name);
            if (!string.IsNullOrWhiteSpace(synchronized) && Path.IsPathFullyQualified(synchronized) &&
                (!OutsideDirectory(path, synchronized) || !OutsideDirectory(synchronized, path)))
            {
                return false;
            }
        }

        // Refuse junctions/cloud placeholders in existing path components. A destination may
        // be missing before the first crash. Its existing ancestors must still be local.
        var components = new Stack<DirectoryInfo>();
        for (DirectoryInfo? directory = new(path); directory is not null; directory = directory.Parent)
        {
            components.Push(directory);
        }
        foreach (DirectoryInfo directory in components)
        {
            try
            {
                FileAttributes attributes = File.GetAttributes(directory.FullName);
                if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline)) != 0 ||
                    (attributes & FileAttributes.Directory) == 0)
                {
                    return false;
                }
            }
            catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
            {
                // Continue checking the existing ancestors.
            }
        }
        return true;
    }

    private static bool OutsideDirectory(string path, string parent)
    {
        string relative = Path.GetRelativePath(parent, path);
        return Path.IsPathRooted(relative) || relative == ".." ||
            relative.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal);
    }

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint GetErrorMode();

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint SetErrorMode(uint mode);
}
