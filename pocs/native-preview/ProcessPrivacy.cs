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
    internal static IReadOnlyList<string> SynchronizationRoots { get; } =
        Array.AsReadOnly(new[] { "OneDrive", "OneDriveCommercial", "OneDriveConsumer" });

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

    internal static uint ReadErrorMode() => GetErrorMode();

    internal static bool CheckPreservedErrorMode(string executableName, uint preserved)
    {
        uint expected = preserved | RequiredErrorMode;
        return ValidateDumpDestination(executableName, testRejectRemoteDestination: false) &&
            (GetErrorMode() & expected) == expected;
    }

    private static bool ValidateDumpDestination(string executableName, bool testRejectRemoteDestination)
    {
        try
        {
            string? localProfile = OrdinaryAbsolute(Environment.GetFolderPath(
                Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.DoNotVerify));
            if (localProfile is null)
            {
                return false;
            }

            // LocalDumps is independent of WER reporting. Read only global and this exe's
            // destination values. The absence of an override means the default user-local path.
            (string Value, RegistryValueKind Kind)? configured = testRejectRemoteDestination
                ? (@"\\invalid.invalid\synthetic-dump", RegistryValueKind.String)
                : ReadDumpFolder($@"{LocalDumpsKey}\{executableName}") ?? ReadDumpFolder(LocalDumpsKey);
            string? path = configured is { } setting
                ? ResolveDumpFolder(setting.Value, setting.Kind, localProfile)
                : Path.Combine(localProfile, "CrashDumps");
            return path is not null && IsUserLocalDumpPath(path, localProfile);
        }
        catch (Exception error) when (error is UnauthorizedAccessException or SecurityException or IOException or ArgumentException)
        {
            return false;
        }
    }

    private static (string Value, RegistryValueKind Kind)? ReadDumpFolder(string key)
    {
        const int FileNotFound = 2;
        const uint ReadRegistry64 = 0x00010000;
        const uint NoExpansion = 0x10000000;
        const uint OnlyStrings = 0x00000002 | 0x00000004;
        var buffer = new char[32768];
        uint bytes = (uint)(buffer.Length * sizeof(char));
        int status = RegGetValueW(new IntPtr(unchecked((int)0x80000002)), key, DumpFolderValue,
            ReadRegistry64 | NoExpansion | OnlyStrings, out RegistryValueKind kind, buffer, ref bytes);
        if (status == FileNotFound)
        {
            return null;
        }
        if (status != 0 || bytes < sizeof(char) || bytes > buffer.Length * sizeof(char) ||
            bytes % sizeof(char) != 0 || buffer[bytes / sizeof(char) - 1] != '\0')
        {
            throw new IOException("Unable to read the local dump destination.");
        }
        return (new string(buffer, 0, (int)(bytes / sizeof(char)) - 1), kind);
    }

    private static string? ResolveDumpFolder(string raw, RegistryValueKind kind, string localProfile)
    {
        if (kind is not (RegistryValueKind.String or RegistryValueKind.ExpandString))
        {
            return null;
        }
        if (kind == RegistryValueKind.ExpandString)
        {
            foreach (string name in new[] { "LOCALAPPDATA", "USERPROFILE" })
            {
                string token = $"%{name}%";
                if (!raw.StartsWith(token, StringComparison.OrdinalIgnoreCase))
                {
                    continue;
                }
                string? known = name == "LOCALAPPDATA" ? localProfile : OrdinaryAbsolute(Environment.GetFolderPath(
                    Environment.SpecialFolder.UserProfile, Environment.SpecialFolderOption.DoNotVerify));
                string? supplied = OrdinaryAbsolute(Environment.GetEnvironmentVariable(name) ?? "");
                string rest = raw[token.Length..];
                if (known is null || !string.Equals(known, supplied, StringComparison.OrdinalIgnoreCase) ||
                    (rest.Length != 0 && rest[0] is not ('\\' or '/')))
                {
                    return null;
                }
                raw = known + rest;
                break;
            }
        }
        return OrdinaryAbsolute(raw);
    }

    private static string? OrdinaryAbsolute(string value)
    {
        string path = value.Replace('/', '\\');
        if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != '\\')
        {
            return null;
        }
        string suffix = path[3..].TrimEnd('\\');
        if (suffix.Length != 0 && suffix.Split('\\').Any(component =>
            component.Length == 0 || component.EndsWith(' ') || component.EndsWith('.') ||
            component.Any(ch => char.IsControl(ch) || ":<>\"|?*%".Contains(ch))))
        {
            return null;
        }
        return path[..3] + suffix;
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
        foreach (string name in SynchronizationRoots)
        {
            string? synchronized = Environment.GetEnvironmentVariable(name);
            if (!string.IsNullOrEmpty(synchronized) &&
                (OrdinaryAbsolute(synchronized) is not { } syncRoot ||
                 !OutsideDirectory(path, syncRoot) || !OutsideDirectory(syncRoot, path)))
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
                const FileAttributes Recall = (FileAttributes)(0x40000 | 0x400000);
                FileAttributes attributes = File.GetAttributes(directory.FullName);
                if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline | Recall)) != 0 ||
                    (attributes & FileAttributes.Directory) == 0)
                {
                    return false;
                }
            }
            catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
            {
                // All ancestors of this missing directory have been checked.
                break;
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

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int RegGetValueW(IntPtr hive, string key, string value, uint flags,
        out RegistryValueKind kind, [Out, MarshalAs(UnmanagedType.LPArray, ArraySubType = UnmanagedType.U2)] char[] data,
        ref uint bytes);
}
