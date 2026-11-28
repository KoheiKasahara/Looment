using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;

namespace Looment.Desktop;

/// Tints the Windows 11 title bar to match the app's canvas so the frame no
/// longer reads as a separate white strip. Older Windows ignores the request.
internal static class WindowTheme
{
    private const int DwmUseImmersiveDarkMode = 20;
    private const int DwmBorderColor = 34;
    private const int DwmCaptionColor = 35;
    private const int DwmTextColor = 36;

    internal static void Apply(Window window, bool dark = false)
    {
        if (new WindowInteropHelper(window).Handle != IntPtr.Zero)
        {
            Tint(window, dark);
            return;
        }
        window.SourceInitialized += (_, _) => Tint(window, dark);
    }

    private static void Tint(Window window, bool dark)
    {
        IntPtr handle = new WindowInteropHelper(window).Handle;
        if (handle == IntPtr.Zero || !OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000))
        {
            return;
        }
        Color caption = dark ? Color.FromRgb(0x1A, 0x1E, 0x1B) : Lookup(window, "Canvas", Color.FromRgb(0xF5, 0xF2, 0xEC));
        Color text = dark ? Color.FromRgb(0xF7, 0xF5, 0xEE) : Lookup(window, "Ink", Color.FromRgb(0x1F, 0x24, 0x20));
        Color border = dark ? Color.FromRgb(0x2C, 0x33, 0x2E) : Lookup(window, "LineStrong", Color.FromRgb(0xCC, 0xC9, 0xBC));
        try
        {
            int on = dark ? 1 : 0;
            DwmSetWindowAttribute(handle, DwmUseImmersiveDarkMode, ref on, sizeof(int));
            int value = ColorRef(caption);
            DwmSetWindowAttribute(handle, DwmCaptionColor, ref value, sizeof(int));
            value = ColorRef(text);
            DwmSetWindowAttribute(handle, DwmTextColor, ref value, sizeof(int));
            value = ColorRef(border);
            DwmSetWindowAttribute(handle, DwmBorderColor, ref value, sizeof(int));
        }
        catch (Exception error) when (error is DllNotFoundException or EntryPointNotFoundException)
        {
            // Purely cosmetic; keep the default frame.
        }
    }

    private static Color Lookup(Window window, string key, Color fallback) =>
        window.TryFindResource(key) is SolidColorBrush brush ? brush.Color : fallback;

    private static int ColorRef(Color color) => color.R | color.G << 8 | color.B << 16;

    [DllImport("dwmapi.dll", ExactSpelling = true)]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);
}
