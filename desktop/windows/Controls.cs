using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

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

/// Compact "?" help badge that opens a styled explanation popover on hover
/// and pins it open on click or keyboard activation until dismissed.
public sealed class HelpTip : Control
{
    public static readonly DependencyProperty TitleProperty =
        DependencyProperty.Register(nameof(Title), typeof(string), typeof(HelpTip),
            new PropertyMetadata("", OnTitleChanged));

    public static readonly DependencyProperty TextProperty =
        DependencyProperty.Register(nameof(Text), typeof(string), typeof(HelpTip),
            new PropertyMetadata(""));

    public static readonly DependencyProperty HasTitleProperty =
        DependencyProperty.Register(nameof(HasTitle), typeof(bool), typeof(HelpTip),
            new PropertyMetadata(false));

    public static readonly DependencyProperty IsOpenProperty =
        DependencyProperty.Register(nameof(IsOpen), typeof(bool), typeof(HelpTip),
            new PropertyMetadata(false, OnIsOpenChanged));

    public static readonly DependencyProperty IsPinnedProperty =
        DependencyProperty.Register(nameof(IsPinned), typeof(bool), typeof(HelpTip),
            new PropertyMetadata(false));

    private Popup? _popup;
    private UIElement? _popupChild;
    private Window? _subscribedWindow;
    private readonly DispatcherTimer _hoverTimer;
    private bool _openingOnHover;

    public HelpTip()
    {
        Focusable = true;
        IsTabStop = true;
        Cursor = Cursors.Hand;
        AutomationProperties.SetName(this, "詳しい説明");
        _hoverTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(140) };
        _hoverTimer.Tick += OnHoverTimerTick;
        Unloaded += (_, _) => CloseAndUnpin();
    }

    public string Title
    {
        get => (string)GetValue(TitleProperty);
        set => SetValue(TitleProperty, value);
    }

    public string Text
    {
        get => (string)GetValue(TextProperty);
        set => SetValue(TextProperty, value);
    }

    public bool HasTitle
    {
        get => (bool)GetValue(HasTitleProperty);
        private set => SetValue(HasTitleProperty, value);
    }

    public bool IsOpen
    {
        get => (bool)GetValue(IsOpenProperty);
        set => SetValue(IsOpenProperty, value);
    }

    public bool IsPinned
    {
        get => (bool)GetValue(IsPinnedProperty);
        private set => SetValue(IsPinnedProperty, value);
    }

    private static void OnTitleChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        var tip = (HelpTip)d;
        string title = (e.NewValue as string)?.Trim() ?? "";
        tip.HasTitle = title.Length > 0;
        AutomationProperties.SetName(tip, title.Length > 0 ? $"詳しい説明：{title}" : "詳しい説明");
    }

    private static void OnIsOpenChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        var tip = (HelpTip)d;
        if ((bool)e.NewValue)
        {
            tip.AttachWindowHandlers();
        }
        else
        {
            tip.IsPinned = false;
            tip.DetachWindowHandlers();
        }
    }

    public override void OnApplyTemplate()
    {
        if (_popupChild is not null)
        {
            _popupChild.MouseEnter -= OnPartMouseEnter;
            _popupChild.MouseLeave -= OnPartMouseLeave;
        }
        base.OnApplyTemplate();
        _popup = GetTemplateChild("PART_Popup") as Popup;
        _popupChild = _popup?.Child;
        if (_popupChild is not null)
        {
            _popupChild.MouseEnter += OnPartMouseEnter;
            _popupChild.MouseLeave += OnPartMouseLeave;
        }
    }

    protected override void OnMouseEnter(MouseEventArgs e)
    {
        base.OnMouseEnter(e);
        ScheduleHover(open: true);
    }

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        base.OnMouseLeave(e);
        if (!IsPinned)
        {
            ScheduleHover(open: false);
        }
    }

    private void OnPartMouseEnter(object sender, MouseEventArgs e) => ScheduleHover(open: true);

    private void OnPartMouseLeave(object sender, MouseEventArgs e)
    {
        if (!IsPinned)
        {
            ScheduleHover(open: false);
        }
    }

    private void ScheduleHover(bool open)
    {
        _hoverTimer.Stop();
        if (open)
        {
            if (IsOpen)
            {
                return;
            }
            _openingOnHover = true;
            _hoverTimer.Interval = TimeSpan.FromMilliseconds(130);
            _hoverTimer.Start();
        }
        else if (IsOpen && !IsPinned)
        {
            _openingOnHover = false;
            _hoverTimer.Interval = TimeSpan.FromMilliseconds(180);
            _hoverTimer.Start();
        }
    }

    private void OnHoverTimerTick(object? sender, EventArgs e)
    {
        _hoverTimer.Stop();
        if (_openingOnHover)
        {
            if (IsMouseOver || (_popupChild?.IsMouseOver ?? false))
            {
                IsOpen = true;
            }
        }
        else if (!IsPinned && !IsMouseOver && !(_popupChild?.IsMouseOver ?? false))
        {
            IsOpen = false;
        }
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonDown(e);
        e.Handled = true;
        _hoverTimer.Stop();
        Focus();
        if (IsPinned && IsOpen)
        {
            CloseAndUnpin();
        }
        else
        {
            IsPinned = true;
            IsOpen = true;
        }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.Key is Key.Space or Key.Enter)
        {
            e.Handled = true;
            _hoverTimer.Stop();
            if (IsPinned && IsOpen)
            {
                CloseAndUnpin();
            }
            else
            {
                IsPinned = true;
                IsOpen = true;
            }
        }
        else if (e.Key == Key.Escape && IsOpen)
        {
            e.Handled = true;
            CloseAndUnpin();
        }
    }

    private void CloseAndUnpin()
    {
        _hoverTimer.Stop();
        IsPinned = false;
        IsOpen = false;
    }

    private void AttachWindowHandlers()
    {
        Window? window = Window.GetWindow(this);
        if (window is null || ReferenceEquals(_subscribedWindow, window))
        {
            return;
        }
        DetachWindowHandlers();
        _subscribedWindow = window;
        window.PreviewMouseDown += OnWindowPreviewMouseDown;
        window.PreviewKeyDown += OnWindowPreviewKeyDown;
        window.Deactivated += OnWindowDeactivated;
        window.LocationChanged += OnWindowLocationChanged;
    }

    private void DetachWindowHandlers()
    {
        if (_subscribedWindow is null)
        {
            return;
        }
        _subscribedWindow.PreviewMouseDown -= OnWindowPreviewMouseDown;
        _subscribedWindow.PreviewKeyDown -= OnWindowPreviewKeyDown;
        _subscribedWindow.Deactivated -= OnWindowDeactivated;
        _subscribedWindow.LocationChanged -= OnWindowLocationChanged;
        _subscribedWindow = null;
    }

    private void OnWindowPreviewMouseDown(object sender, MouseButtonEventArgs e)
    {
        if (!IsOpen)
        {
            return;
        }
        if (e.OriginalSource is DependencyObject target &&
            (IsDescendantOfSelf(target, this) || (_popupChild is not null && IsDescendantOfSelf(target, _popupChild))))
        {
            return;
        }
        CloseAndUnpin();
    }

    private void OnWindowPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape && IsOpen)
        {
            CloseAndUnpin();
        }
    }

    private void OnWindowDeactivated(object? sender, EventArgs e) => CloseAndUnpin();

    private void OnWindowLocationChanged(object? sender, EventArgs e) => CloseAndUnpin();

    private static bool IsDescendantOfSelf(DependencyObject node, DependencyObject ancestor)
    {
        DependencyObject? current = node;
        while (current is not null)
        {
            if (ReferenceEquals(current, ancestor))
            {
                return true;
            }
            current = current is Visual or System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(current)
                : LogicalTreeHelper.GetParent(current);
        }
        return false;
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
