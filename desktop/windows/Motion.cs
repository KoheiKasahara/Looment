using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace Looment.Desktop;

/// Shared motion timings. Every duration collapses to zero when Windows'
/// "Animation effects" setting is off, so XAML storyboards and code share one switch.
public static class Motion
{
    private static readonly bool Enabled = SystemParameters.ClientAreaAnimation;

    public static Duration Fast { get; } = Make(120);
    public static Duration Normal { get; } = Make(200);
    public static Duration Slow { get; } = Make(320);

    private static Duration Make(int milliseconds) =>
        new(Enabled ? TimeSpan.FromMilliseconds(milliseconds) : TimeSpan.Zero);

    private static IEasingFunction EaseOut { get; } = Frozen(new CubicEase { EasingMode = EasingMode.EaseOut });
    private static IEasingFunction Overshoot { get; } = Frozen(new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.35 });

    private static IEasingFunction Frozen(EasingFunctionBase easing)
    {
        easing.Freeze();
        return easing;
    }

    /// A screen or panel entering: fade in while rising a few pixels.
    internal static void Enter(UIElement element, double rise = 10)
    {
        if (!Enabled)
        {
            return;
        }
        var shift = new TranslateTransform(0, rise);
        element.RenderTransform = shift;
        element.BeginAnimation(UIElement.OpacityProperty,
            new DoubleAnimation(0, 1, Normal) { EasingFunction = EaseOut });
        var rising = new DoubleAnimation(rise, 0, Slow) { EasingFunction = EaseOut };
        rising.Completed += (_, _) =>
        {
            if (ReferenceEquals(element.RenderTransform, shift))
            {
                // Drop the transform so text renders on whole pixels again.
                element.RenderTransform = Transform.Identity;
            }
        };
        shift.BeginAnimation(TranslateTransform.YProperty, rising);
    }

    /// A small celebratory pop for completion and confirmation surfaces.
    internal static void Pop(FrameworkElement element)
    {
        if (!Enabled)
        {
            return;
        }
        var scale = new ScaleTransform(0.96, 0.96);
        element.RenderTransformOrigin = new Point(0.5, 0.5);
        element.RenderTransform = scale;
        element.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, Normal) { EasingFunction = EaseOut });
        var grow = new DoubleAnimation(0.96, 1, Slow) { EasingFunction = Overshoot };
        grow.Completed += (_, _) =>
        {
            if (ReferenceEquals(element.RenderTransform, scale))
            {
                element.RenderTransform = Transform.Identity;
            }
        };
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
    }

    /// Draws a stroke from its start, like a pen tracing a check mark.
    internal static void Draw(System.Windows.Shapes.Shape shape, double length, double delayMs = 0)
    {
        if (!Enabled || shape.StrokeThickness <= 0)
        {
            return;
        }
        double units = length / shape.StrokeThickness;
        shape.StrokeDashArray = [units, units];
        shape.StrokeDashOffset = units;
        var drawing = new DoubleAnimation(units, 0, Slow)
        {
            BeginTime = TimeSpan.FromMilliseconds(delayMs),
            EasingFunction = EaseOut
        };
        drawing.Completed += (_, _) =>
        {
            shape.BeginAnimation(System.Windows.Shapes.Shape.StrokeDashOffsetProperty, null);
            shape.StrokeDashOffset = 0;
            shape.StrokeDashArray = null;
        };
        shape.BeginAnimation(System.Windows.Shapes.Shape.StrokeDashOffsetProperty, drawing);
    }

    /// Fades content that changed in place (titles, summaries).
    internal static void Refresh(UIElement element)
    {
        if (Enabled)
        {
            element.BeginAnimation(UIElement.OpacityProperty,
                new DoubleAnimation(0.35, 1, Normal) { EasingFunction = EaseOut });
        }
    }
}
