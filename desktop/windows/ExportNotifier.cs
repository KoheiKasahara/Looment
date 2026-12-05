using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Threading;

namespace Looment.Desktop;

/// Native Windows completion sound, taskbar flash, and balloon/toast notification
/// for finished exports, using only standard Win32 APIs (no external packages).
internal sealed class ExportNotifier : IDisposable
{
    private const uint MbIconAsterisk = 0x0000_0040;
    private const uint MbIconExclamation = 0x0000_0030;

    private const uint FlashwTray = 0x0000_0002;
    private const uint FlashwTimerNoFg = 0x0000_000C;

    private const uint NimAdd = 0x0000_0000;
    private const uint NimModify = 0x0000_0001;
    private const uint NimDelete = 0x0000_0002;

    private const uint NifIcon = 0x0000_0002;
    private const uint NifTip = 0x0000_0004;
    private const uint NifInfo = 0x0000_0010;

    private const uint NiifInfo = 0x0000_0001;
    private const uint NiifWarning = 0x0000_0002;
    private const uint NotifyIconId = 0x4C4D_4E54;

    private const uint WmGetIcon = 0x007F;
    private const nint IconSmall2 = 2;
    private const nint IconSmall = 0;
    private const nint IdiApplication = 32512;

    private readonly DispatcherTimer _cleanupTimer = new() { Interval = TimeSpan.FromSeconds(10) };
    private nint _activeHwnd;
    private bool _iconAdded;
    private bool _disposed;

    internal ExportNotifier()
    {
        _cleanupTimer.Tick += (_, _) => RemoveIcon();
    }

    internal void Notify(Window window, string title, string message, bool warning)
    {
        if (_disposed)
        {
            return;
        }
        try
        {
            _ = MessageBeep(warning ? MbIconExclamation : MbIconAsterisk);
            nint hwnd = new WindowInteropHelper(window).Handle;
            if (hwnd == IntPtr.Zero)
            {
                return;
            }
            if (!window.IsActive)
            {
                var flash = new FlashWInfo
                {
                    cbSize = (uint)Marshal.SizeOf<FlashWInfo>(),
                    hwnd = hwnd,
                    dwFlags = FlashwTray | FlashwTimerNoFg,
                    uCount = 5,
                    dwTimeout = 0
                };
                _ = FlashWindowEx(ref flash);
            }
            ShowBalloonToast(hwnd, title, message, warning);
        }
        catch (Exception error) when (error is SEHException or ExternalException or InvalidOperationException)
        {
            // Notifications are best-effort and must never interrupt the app.
        }
    }

    private void ShowBalloonToast(nint hwnd, string title, string message, bool warning)
    {
        nint icon = SendMessageW(hwnd, WmGetIcon, IconSmall2, IntPtr.Zero);
        if (icon == IntPtr.Zero)
        {
            icon = SendMessageW(hwnd, WmGetIcon, IconSmall, IntPtr.Zero);
        }
        if (icon == IntPtr.Zero)
        {
            icon = LoadIconW(IntPtr.Zero, IdiApplication);
        }

        if (_iconAdded && _activeHwnd != hwnd)
        {
            RemoveIcon();
        }
        var data = new NotifyIconData
        {
            cbSize = (uint)Marshal.SizeOf<NotifyIconData>(),
            hWnd = hwnd,
            uID = NotifyIconId,
            uFlags = NifIcon | NifTip | NifInfo,
            hIcon = icon,
            szTip = Truncate("Looment — 思い出ムービー", 127),
            szInfoTitle = Truncate(title, 63),
            szInfo = Truncate(message, 255),
            uTimeoutOrVersion = 6000,
            dwInfoFlags = warning ? NiifWarning : NiifInfo
        };
        bool ok = Shell_NotifyIconW(_iconAdded ? NimModify : NimAdd, ref data);
        if (ok)
        {
            _activeHwnd = hwnd;
            _iconAdded = true;
            _cleanupTimer.Stop();
            _cleanupTimer.Start();
        }
    }

    internal void RemoveIcon()
    {
        _cleanupTimer.Stop();
        if (!_iconAdded || _activeHwnd == IntPtr.Zero)
        {
            _iconAdded = false;
            return;
        }
        try
        {
            var data = new NotifyIconData
            {
                cbSize = (uint)Marshal.SizeOf<NotifyIconData>(),
                hWnd = _activeHwnd,
                uID = NotifyIconId
            };
            _ = Shell_NotifyIconW(NimDelete, ref data);
        }
        catch (Exception error) when (error is SEHException or ExternalException)
        {
        }
        finally
        {
            _iconAdded = false;
            _activeHwnd = IntPtr.Zero;
        }
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }
        _disposed = true;
        RemoveIcon();
    }

    private static string Truncate(string value, int maxLength) =>
        value.Length <= maxLength ? value : value[..maxLength];

    [StructLayout(LayoutKind.Sequential)]
    private struct FlashWInfo
    {
        public uint cbSize;
        public nint hwnd;
        public uint dwFlags;
        public uint uCount;
        public uint dwTimeout;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NotifyIconData
    {
        public uint cbSize;
        public nint hWnd;
        public uint uID;
        public uint uFlags;
        public uint uCallbackMessage;
        public nint hIcon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string szTip;
        public uint dwState;
        public uint dwStateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string szInfo;
        public uint uTimeoutOrVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
        public string szInfoTitle;
        public uint dwInfoFlags;
        public Guid guidItem;
        public nint hBalloonIcon;
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool MessageBeep(uint uType);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool FlashWindowEx(ref FlashWInfo pwfi);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint SendMessageW(nint hWnd, uint msg, nint wParam, nint lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint LoadIconW(nint hInstance, nint lpIconName);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool Shell_NotifyIconW(uint dwMessage, ref NotifyIconData lpData);
}
