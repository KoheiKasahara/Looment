using System.Windows;
using System.Windows.Controls;

namespace Looment.Desktop;

/// A raised surface. The shadow is drawn by a sibling layer behind the content
/// rather than by an Effect on the content itself: WPF turns ClearType off for
/// any text under an Effect, which made every card's text render in grayscale.
public sealed class Card : ContentControl
{
    public static readonly DependencyProperty CornerRadiusProperty =
        Border.CornerRadiusProperty.AddOwner(typeof(Card), new FrameworkPropertyMetadata(new CornerRadius(12)));

    public CornerRadius CornerRadius
    {
        get => (CornerRadius)GetValue(CornerRadiusProperty);
        set => SetValue(CornerRadiusProperty, value);
    }
}

/// Wraps photo tiles into as many equal columns as fit, so the grid always
/// fills the row instead of leaving a ragged gap on the right.
public sealed class TileWrapPanel : Panel
{
    public static readonly DependencyProperty MinItemWidthProperty =
        DependencyProperty.Register(nameof(MinItemWidth), typeof(double), typeof(TileWrapPanel),
            new FrameworkPropertyMetadata(132.0, FrameworkPropertyMetadataOptions.AffectsMeasure));

    public double MinItemWidth
    {
        get => (double)GetValue(MinItemWidthProperty);
        set => SetValue(MinItemWidthProperty, value);
    }

    private (int Columns, double Width) Layout(double available)
    {
        if (double.IsInfinity(available) || available <= 0)
        {
            return (Math.Max(1, InternalChildren.Count), MinItemWidth);
        }
        int columns = Math.Max(1, (int)Math.Floor(available / MinItemWidth));
        return (columns, Math.Floor(available / columns));
    }

    protected override Size MeasureOverride(Size availableSize)
    {
        var (columns, width) = Layout(availableSize.Width);
        double total = 0, row = 0;
        for (int index = 0; index < InternalChildren.Count; index++)
        {
            UIElement child = InternalChildren[index];
            child.Measure(new Size(width, double.PositiveInfinity));
            row = Math.Max(row, child.DesiredSize.Height);
            if (index % columns == columns - 1 || index == InternalChildren.Count - 1)
            {
                total += row;
                row = 0;
            }
        }
        double usedWidth = double.IsInfinity(availableSize.Width) ? columns * width : availableSize.Width;
        return new Size(usedWidth, total);
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        var (columns, width) = Layout(finalSize.Width);
        double y = 0, row = 0;
        for (int index = 0; index < InternalChildren.Count; index++)
        {
            UIElement child = InternalChildren[index];
            int column = index % columns;
            if (column == 0 && index > 0)
            {
                y += row;
                row = 0;
            }
            row = Math.Max(row, child.DesiredSize.Height);
            child.Arrange(new Rect(column * width, y, width, child.DesiredSize.Height));
        }
        return finalSize;
    }
}
