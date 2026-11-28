using System.Windows;
using System.Windows.Media;

namespace Looment.Desktop;

internal static class UiHints
{
    public static readonly DependencyProperty PlaceholderProperty =
        DependencyProperty.RegisterAttached("Placeholder", typeof(string), typeof(UiHints), new PropertyMetadata(""));

    public static string GetPlaceholder(DependencyObject obj) => (string)obj.GetValue(PlaceholderProperty);
    public static void SetPlaceholder(DependencyObject obj, string value) => obj.SetValue(PlaceholderProperty, value);

    public static readonly DependencyProperty StepNumberProperty =
        DependencyProperty.RegisterAttached("StepNumber", typeof(string), typeof(UiHints), new PropertyMetadata(""));

    public static string GetStepNumber(DependencyObject obj) => (string)obj.GetValue(StepNumberProperty);
    public static void SetStepNumber(DependencyObject obj, string value) => obj.SetValue(StepNumberProperty, value);

    public static readonly DependencyProperty StepSubtitleProperty =
        DependencyProperty.RegisterAttached("StepSubtitle", typeof(string), typeof(UiHints), new PropertyMetadata(""));

    public static string GetStepSubtitle(DependencyObject obj) => (string)obj.GetValue(StepSubtitleProperty);
    public static void SetStepSubtitle(DependencyObject obj, string value) => obj.SetValue(StepSubtitleProperty, value);

    public static readonly DependencyProperty StepDoneProperty =
        DependencyProperty.RegisterAttached("StepDone", typeof(bool), typeof(UiHints), new PropertyMetadata(false));

    public static bool GetStepDone(DependencyObject obj) => (bool)obj.GetValue(StepDoneProperty);
    public static void SetStepDone(DependencyObject obj, bool value) => obj.SetValue(StepDoneProperty, value);

    public static readonly DependencyProperty StepBadgeProperty =
        DependencyProperty.RegisterAttached("StepBadge", typeof(string), typeof(UiHints), new PropertyMetadata(""));

    public static string GetStepBadge(DependencyObject obj) => (string)obj.GetValue(StepBadgeProperty);
    public static void SetStepBadge(DependencyObject obj, string value) => obj.SetValue(StepBadgeProperty, value);

    public static readonly DependencyProperty StepAlertProperty =
        DependencyProperty.RegisterAttached("StepAlert", typeof(bool), typeof(UiHints), new PropertyMetadata(false));

    public static bool GetStepAlert(DependencyObject obj) => (bool)obj.GetValue(StepAlertProperty);
    public static void SetStepAlert(DependencyObject obj, bool value) => obj.SetValue(StepAlertProperty, value);

    /// Where a sidebar step sits in the guided flow: "first", "middle", "last", or "" for no connector.
    public static readonly DependencyProperty StepLineProperty =
        DependencyProperty.RegisterAttached("StepLine", typeof(string), typeof(UiHints), new PropertyMetadata(""));

    public static string GetStepLine(DependencyObject obj) => (string)obj.GetValue(StepLineProperty);
    public static void SetStepLine(DependencyObject obj, string value) => obj.SetValue(StepLineProperty, value);

    /// Progress of an inline checklist card: "idle", "active" or "done".
    public static readonly DependencyProperty StepStateProperty =
        DependencyProperty.RegisterAttached("StepState", typeof(string), typeof(UiHints),
            new FrameworkPropertyMetadata("idle", FrameworkPropertyMetadataOptions.Inherits));

    public static string GetStepState(DependencyObject obj) => (string)obj.GetValue(StepStateProperty);
    public static void SetStepState(DependencyObject obj, string value) => obj.SetValue(StepStateProperty, value);

    /// Semantic colour of a banner, pill or text: "neutral", "success", "warning", "info" or "danger".
    /// Inherited, so text and icons inside a toned container follow it without code.
    public static readonly DependencyProperty ToneProperty =
        DependencyProperty.RegisterAttached("Tone", typeof(string), typeof(UiHints),
            new FrameworkPropertyMetadata("neutral", FrameworkPropertyMetadataOptions.Inherits));

    public static string GetTone(DependencyObject obj) => (string)obj.GetValue(ToneProperty);
    public static void SetTone(DependencyObject obj, string value) => obj.SetValue(ToneProperty, value);

    /// Selected state of a chip or segment that behaves like a radio choice.
    public static readonly DependencyProperty IsActiveProperty =
        DependencyProperty.RegisterAttached("IsActive", typeof(bool), typeof(UiHints), new PropertyMetadata(false));

    public static bool GetIsActive(DependencyObject obj) => (bool)obj.GetValue(IsActiveProperty);
    public static void SetIsActive(DependencyObject obj, bool value) => obj.SetValue(IsActiveProperty, value);

    /// Line icon shown before a button's text (24x24 stroke geometry).
    public static readonly DependencyProperty IconProperty =
        DependencyProperty.RegisterAttached("Icon", typeof(Geometry), typeof(UiHints), new PropertyMetadata(null));

    public static Geometry? GetIcon(DependencyObject obj) => (Geometry?)obj.GetValue(IconProperty);
    public static void SetIcon(DependencyObject obj, Geometry? value) => obj.SetValue(IconProperty, value);

    // Per-variant colours read by the shared button template.
    public static readonly DependencyProperty CornerRadiusProperty =
        DependencyProperty.RegisterAttached("CornerRadius", typeof(CornerRadius), typeof(UiHints), new PropertyMetadata(new CornerRadius(8)));

    public static CornerRadius GetCornerRadius(DependencyObject obj) => (CornerRadius)obj.GetValue(CornerRadiusProperty);
    public static void SetCornerRadius(DependencyObject obj, CornerRadius value) => obj.SetValue(CornerRadiusProperty, value);

    public static readonly DependencyProperty HoverBackgroundProperty = RegisterBrush("HoverBackground");
    public static Brush? GetHoverBackground(DependencyObject obj) => (Brush?)obj.GetValue(HoverBackgroundProperty);
    public static void SetHoverBackground(DependencyObject obj, Brush? value) => obj.SetValue(HoverBackgroundProperty, value);

    public static readonly DependencyProperty HoverBorderBrushProperty = RegisterBrush("HoverBorderBrush");
    public static Brush? GetHoverBorderBrush(DependencyObject obj) => (Brush?)obj.GetValue(HoverBorderBrushProperty);
    public static void SetHoverBorderBrush(DependencyObject obj, Brush? value) => obj.SetValue(HoverBorderBrushProperty, value);

    public static readonly DependencyProperty HoverForegroundProperty = RegisterBrush("HoverForeground");
    public static Brush? GetHoverForeground(DependencyObject obj) => (Brush?)obj.GetValue(HoverForegroundProperty);
    public static void SetHoverForeground(DependencyObject obj, Brush? value) => obj.SetValue(HoverForegroundProperty, value);

    public static readonly DependencyProperty PressedBackgroundProperty = RegisterBrush("PressedBackground");
    public static Brush? GetPressedBackground(DependencyObject obj) => (Brush?)obj.GetValue(PressedBackgroundProperty);
    public static void SetPressedBackground(DependencyObject obj, Brush? value) => obj.SetValue(PressedBackgroundProperty, value);

    public static readonly DependencyProperty ActiveBackgroundProperty = RegisterBrush("ActiveBackground");
    public static Brush? GetActiveBackground(DependencyObject obj) => (Brush?)obj.GetValue(ActiveBackgroundProperty);
    public static void SetActiveBackground(DependencyObject obj, Brush? value) => obj.SetValue(ActiveBackgroundProperty, value);

    public static readonly DependencyProperty ActiveBorderBrushProperty = RegisterBrush("ActiveBorderBrush");
    public static Brush? GetActiveBorderBrush(DependencyObject obj) => (Brush?)obj.GetValue(ActiveBorderBrushProperty);
    public static void SetActiveBorderBrush(DependencyObject obj, Brush? value) => obj.SetValue(ActiveBorderBrushProperty, value);

    public static readonly DependencyProperty ActiveForegroundProperty = RegisterBrush("ActiveForeground");
    public static Brush? GetActiveForeground(DependencyObject obj) => (Brush?)obj.GetValue(ActiveForegroundProperty);
    public static void SetActiveForeground(DependencyObject obj, Brush? value) => obj.SetValue(ActiveForegroundProperty, value);

    /// Clips an element to a rounded rectangle that follows its size (for photos of any size).
    public static readonly DependencyProperty ClipRadiusProperty =
        DependencyProperty.RegisterAttached("ClipRadius", typeof(double), typeof(UiHints),
            new PropertyMetadata(0.0, OnClipRadiusChanged));

    public static double GetClipRadius(DependencyObject obj) => (double)obj.GetValue(ClipRadiusProperty);
    public static void SetClipRadius(DependencyObject obj, double value) => obj.SetValue(ClipRadiusProperty, value);

    /// Rounds a Border into a true pill (radius = half its height). A fixed large
    /// radius on a short Border makes WPF draw a pointed lens shape instead.
    public static readonly DependencyProperty AutoPillProperty =
        DependencyProperty.RegisterAttached("AutoPill", typeof(bool), typeof(UiHints),
            new PropertyMetadata(false, OnAutoPillChanged));

    public static bool GetAutoPill(DependencyObject obj) => (bool)obj.GetValue(AutoPillProperty);
    public static void SetAutoPill(DependencyObject obj, bool value) => obj.SetValue(AutoPillProperty, value);

    private static void OnAutoPillChanged(DependencyObject obj, DependencyPropertyChangedEventArgs args)
    {
        if (obj is not System.Windows.Controls.Border border)
        {
            return;
        }
        border.SizeChanged -= RoundPill;
        if ((bool)args.NewValue)
        {
            border.SizeChanged += RoundPill;
            ApplyPill(border);
        }
    }

    private static void RoundPill(object sender, SizeChangedEventArgs args) => ApplyPill((System.Windows.Controls.Border)sender);

    private static void ApplyPill(System.Windows.Controls.Border border)
    {
        double radius = border.ActualHeight / 2;
        if (radius > 0)
        {
            border.CornerRadius = new CornerRadius(radius);
        }
    }

    private static DependencyProperty RegisterBrush(string name) =>
        DependencyProperty.RegisterAttached(name, typeof(Brush), typeof(UiHints), new PropertyMetadata(null));

    private static void OnClipRadiusChanged(DependencyObject obj, DependencyPropertyChangedEventArgs args)
    {
        if (obj is not FrameworkElement element)
        {
            return;
        }
        element.SizeChanged -= UpdateClip;
        if ((double)args.NewValue > 0)
        {
            element.SizeChanged += UpdateClip;
            ApplyClip(element);
        }
        else
        {
            element.Clip = null;
        }
    }

    private static void UpdateClip(object sender, SizeChangedEventArgs args) => ApplyClip((FrameworkElement)sender);

    private static void ApplyClip(FrameworkElement element)
    {
        double radius = GetClipRadius(element);
        var clip = new RectangleGeometry(new Rect(0, 0, element.ActualWidth, element.ActualHeight), radius, radius);
        clip.Freeze();
        element.Clip = clip;
    }
}
