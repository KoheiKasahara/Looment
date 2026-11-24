using System.Windows;

namespace Momentia.Desktop;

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
}
