using System.Windows;
using System.Windows.Media;
using GlassDock.Services;

namespace GlassDock.Views.Controls;

/// <summary>
/// Ultra-lightweight GPU-drawn frosted glass pill renderer.
/// Updates width/left/radius via InvalidateVisual() directly without triggering WPF Measure/Arrange layout passes.
/// </summary>
public sealed class GlassPillVisual : FrameworkElement
{
    private double _pillLeft;
    private double _pillTop;
    private double _pillWidth;
    private double _pillHeight;
    private double _cornerRadius = 22.0;
    private bool _isDragOver;
    private GlassPalette? _palette;

    private static readonly Brush DragFillBrush = CreateFrozenBrush(Color.FromArgb(46, 96, 165, 250));
    private static readonly Pen DragPen = CreateFrozenPen(Color.FromArgb(200, 96, 165, 250), 2.0);

    public Rect CurrentPillRect => new(_pillLeft, _pillTop, Math.Max(0, _pillWidth), Math.Max(0, _pillHeight));
    public double CurrentCornerRadius => _cornerRadius;

    public void UpdatePalette(GlassPalette palette)
    {
        _palette = palette;
        InvalidateVisual();
    }

    public void SetDragOver(bool dragOver)
    {
        if (_isDragOver == dragOver) return;
        _isDragOver = dragOver;
        InvalidateVisual();
    }

    public void UpdateGeometry(double left, double top, double width, double height, double cornerRadius)
    {
        if (Math.Abs(_pillLeft - left) < 0.15 &&
            Math.Abs(_pillTop - top) < 0.15 &&
            Math.Abs(_pillWidth - width) < 0.15 &&
            Math.Abs(_pillHeight - height) < 0.15 &&
            Math.Abs(_cornerRadius - cornerRadius) < 0.15)
        {
            return;
        }

        _pillLeft = left;
        _pillTop = top;
        _pillWidth = Math.Max(0, width);
        _pillHeight = Math.Max(0, height);
        _cornerRadius = Math.Max(0, cornerRadius);
        InvalidateVisual();
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (_palette == null || _pillWidth <= 4 || _pillHeight <= 4)
            return;

        double r = Math.Min(_cornerRadius, Math.Min(_pillWidth, _pillHeight) * 0.5);
        var rect = new Rect(_pillLeft, _pillTop, _pillWidth, _pillHeight);

        // 1. Main frosted glass surface + crisp 1px top-highlight border
        var borderPen = new Pen(_palette.BorderBrush, 1.0);
        dc.DrawRoundedRectangle(_palette.SurfaceBrush, borderPen, rect, r, r);

        // 2. Subtle top-half specular sheen clipped inside pill
        var clipGeom = new RectangleGeometry(rect, r, r);
        dc.PushClip(clipGeom);
        var sheenRect = new Rect(_pillLeft, _pillTop, _pillWidth, _pillHeight * 0.48);
        dc.DrawRectangle(_palette.TopSheenBrush, null, sheenRect);
        dc.Pop();

        // 3. Soft accent outer rim glow
        if (_palette.GlowBorderBrush is SolidColorBrush scb && scb.Color.A > 2)
        {
            var glowRect = new Rect(_pillLeft - 0.5, _pillTop - 0.5, _pillWidth + 1.0, _pillHeight + 1.0);
            var glowPen = new Pen(_palette.GlowBorderBrush, 1.25);
            dc.DrawRoundedRectangle(null, glowPen, glowRect, r + 0.5, r + 0.5);
        }

        // 4. Drag-drop highlight overlay
        if (_isDragOver)
        {
            dc.DrawRoundedRectangle(DragFillBrush, DragPen, rect, r, r);
        }
    }

    private static Brush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private static Pen CreateFrozenPen(Color c, double thickness)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        var p = new Pen(b, thickness);
        p.Freeze();
        return p;
    }
}
