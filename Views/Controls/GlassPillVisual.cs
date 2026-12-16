using System.Windows;
using System.Windows.Media;
using GlassDock.Services;

namespace GlassDock.Views.Controls;

/// <summary>
/// Ultra-lightweight GPU-drawn frosted glass pill renderer.
/// Updates width/left/radius via InvalidateVisual() directly without triggering WPF Measure/Arrange layout passes,
/// and provides exact pill-scoped hit-testing so every pixel outside the pill remains 100% OS click-through.
/// </summary>
public sealed class GlassPillVisual : FrameworkElement
{
    private double _pillLeft;
    private double _pillTop;
    private double _pillWidth;
    private double _pillHeight;
    private double _cornerRadius = 34.0;
    private double _hoverHeadroom;
    private bool _isDragOver;
    private GlassPalette? _palette;
    private Pen? _borderPen;
    private Pen? _glowPen;

    private static readonly Brush DragFillBrush = CreateFrozenBrush(Color.FromArgb(46, 96, 165, 250));
    private static readonly Pen DragPen = CreateFrozenPen(Color.FromArgb(200, 96, 165, 250), 2.0);
    private static readonly Brush ShadowOuterBrush = CreateFrozenBrush(Color.FromArgb(26, 0, 0, 0));
    private static readonly Brush ShadowMidBrush = CreateFrozenBrush(Color.FromArgb(44, 0, 0, 0));
    private static readonly Brush ShadowInnerBrush = CreateFrozenBrush(Color.FromArgb(58, 0, 0, 0));

    public Rect CurrentPillRect => new(_pillLeft, _pillTop, Math.Max(0, _pillWidth), Math.Max(0, _pillHeight));
    public double CurrentCornerRadius => _cornerRadius;
    public double CurrentHoverHeadroom => _hoverHeadroom;

    public void UpdatePalette(GlassPalette palette)
    {
        _palette = palette;

        _borderPen = new Pen(palette.BorderBrush, 1.0);
        _borderPen.Freeze();

        if (palette.GlowBorderBrush is SolidColorBrush scb && scb.Color.A > 2)
        {
            _glowPen = new Pen(palette.GlowBorderBrush, 1.25);
            _glowPen.Freeze();
        }
        else
        {
            _glowPen = null;
        }

        InvalidateVisual();
    }

    public void SetHoverHeadroom(double extraTopDip)
    {
        _hoverHeadroom = Math.Max(0.0, extraTopDip);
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

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters)
    {
        if (_pillWidth <= 4 || _pillHeight <= 4)
            return null;

        Point pt = hitTestParameters.HitPoint;
        double top = Math.Max(0.0, _pillTop - _hoverHeadroom);
        double bottom = _pillTop + _pillHeight + (_hoverHeadroom > 0.0 ? 12.0 : 0.0);

        if (pt.X >= _pillLeft && pt.X <= _pillLeft + _pillWidth &&
            pt.Y >= top && pt.Y <= bottom)
        {
            return new PointHitTestResult(this, pt);
        }

        return null;
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (_palette == null || _pillWidth <= 4 || _pillHeight <= 4)
            return;

        double r = Math.Min(_cornerRadius, Math.Min(_pillWidth, _pillHeight) * 0.5);
        var rect = new Rect(_pillLeft, _pillTop, _pillWidth, _pillHeight);

        // 0. Lightweight multi-layer ambient drop shadow (avoids full-screen-width DropShadowEffect offscreen buffer)
        dc.DrawRoundedRectangle(ShadowOuterBrush, null, new Rect(_pillLeft - 4, _pillTop + 4, _pillWidth + 8, _pillHeight + 8), r + 4, r + 4);
        dc.DrawRoundedRectangle(ShadowMidBrush, null, new Rect(_pillLeft - 2, _pillTop + 3, _pillWidth + 4, _pillHeight + 5), r + 2, r + 2);
        dc.DrawRoundedRectangle(ShadowInnerBrush, null, new Rect(_pillLeft - 1, _pillTop + 2, _pillWidth + 2, _pillHeight + 3), r + 1, r + 1);

        // 1. Main frosted glass surface + crisp 1px top-highlight border
        dc.DrawRoundedRectangle(_palette.SurfaceBrush, _borderPen, rect, r, r);

        // 2. Subtle top-half specular sheen clipped inside pill
        var clipGeom = new RectangleGeometry(rect, r, r);
        dc.PushClip(clipGeom);
        var sheenRect = new Rect(_pillLeft, _pillTop, _pillWidth, _pillHeight * 0.46);
        dc.DrawRectangle(_palette.TopSheenBrush, null, sheenRect);
        dc.Pop();

        // 3. Soft accent outer rim glow
        if (_glowPen != null)
        {
            var glowRect = new Rect(_pillLeft - 0.5, _pillTop - 0.5, _pillWidth + 1.0, _pillHeight + 1.0);
            dc.DrawRoundedRectangle(null, _glowPen, glowRect, r + 0.5, r + 0.5);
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
