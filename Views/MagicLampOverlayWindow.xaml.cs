using System.Diagnostics;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Media.Media3D;
using GlassDock.Native;

namespace GlassDock.Views;

public partial class MagicLampOverlayWindow : Window
{
    private const int MeshCols = 10;
    private const int MeshRows = 30;

    private readonly Point3D[] _pointBuffer = new Point3D[(MeshCols + 1) * (MeshRows + 1)];
    private readonly Stopwatch _stopwatch = new();

    private Rect _windowRectDip;
    private Rect _iconRectDip;
    private double _durationMs;
    private bool _isRestore;
    private bool _isAnimating;
    private ImageBrush? _materialBrush;
    private TaskCompletionSource<bool>? _activeTcs;

    public MagicLampOverlayWindow()
    {
        InitializeComponent();
        InitializeStaticMeshTopology();
        SourceInitialized += (_, _) =>
        {
            WindowBlurHelper.HideFromAltTab(this, noActivate: true, clickThrough: true);
        };
    }

    private void InitializeStaticMeshTopology()
    {
        var uvs = new PointCollection((MeshCols + 1) * (MeshRows + 1));
        for (int r = 0; r <= MeshRows; r++)
        {
            double v = (double)r / MeshRows;
            for (int c = 0; c <= MeshCols; c++)
            {
                double u = (double)c / MeshCols;
                uvs.Add(new Point(u, v));
            }
        }
        uvs.Freeze();
        WarpMesh.TextureCoordinates = uvs;

        var indices = new Int32Collection(MeshCols * MeshRows * 6);
        int stride = MeshCols + 1;
        for (int r = 0; r < MeshRows; r++)
        {
            for (int c = 0; c < MeshCols; c++)
            {
                int tl = r * stride + c;
                int tr = tl + 1;
                int bl = tl + stride;
                int br = bl + 1;

                // Counter-clockwise winding facing +Z camera
                indices.Add(tl);
                indices.Add(bl);
                indices.Add(tr);

                indices.Add(tr);
                indices.Add(bl);
                indices.Add(br);
            }
        }
        indices.Freeze();
        WarpMesh.TriangleIndices = indices;
    }

    public Task PlayAnimationAsync(
        BitmapSource snapshot,
        Rect windowScreenPixels,
        Rect iconScreenPixels,
        bool isRestore,
        int durationMs)
    {
        CancelCurrentAnimation();

        // Span entire virtual screen so multi-monitor windows animate cleanly into the primary monitor Dock
        Left = SystemParameters.VirtualScreenLeft;
        Top = SystemParameters.VirtualScreenTop;
        Width = SystemParameters.VirtualScreenWidth;
        Height = SystemParameters.VirtualScreenHeight;

        Show();
        WindowBlurHelper.EnsureTopmostNoActivate(this);

        // Convert physical pixel rects to overlay-local DIP coordinates
        var source = PresentationSource.FromVisual(this);
        Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;

        _windowRectDip = TransformRectToLocalDip(windowScreenPixels, fromDevice);
        _iconRectDip = TransformRectToLocalDip(iconScreenPixels, fromDevice);
        _durationMs = Math.Clamp(durationMs, 140, 1200);
        _isRestore = isRestore;

        // Configure orthographic camera to 1:1 DIP space matching the overlay
        OrthoCamera.Position = new Point3D(Width / 2.0, Height / 2.0, 1000);
        OrthoCamera.Width = Width;

        _materialBrush = new ImageBrush(snapshot)
        {
            Stretch = Stretch.Fill,
            TileMode = TileMode.None,
            ViewportUnits = BrushMappingMode.RelativeToBoundingBox,
            Opacity = isRestore ? 0.15 : 1.0
        };
        RenderOptions.SetBitmapScalingMode(_materialBrush, BitmapScalingMode.HighQuality);

        var mat = new DiffuseMaterial(_materialBrush);
        WarpModel.Material = mat;
        WarpModel.BackMaterial = mat;

        // Render initial frame immediately before showing next tick to avoid 1-frame flash
        UpdateMeshGeometry(isRestore ? 1.0 : 0.0);

        _activeTcs = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _isAnimating = true;
        _stopwatch.Restart();
        CompositionTarget.Rendering += OnRenderFrame;

        return _activeTcs.Task;
    }

    public void CancelCurrentAnimation()
    {
        if (!_isAnimating) return;

        CompositionTarget.Rendering -= OnRenderFrame;
        _isAnimating = false;
        _stopwatch.Stop();
        WarpModel.Material = null;
        WarpModel.BackMaterial = null;
        _materialBrush = null;
        Hide();

        var tcs = _activeTcs;
        _activeTcs = null;
        tcs?.TrySetResult(false);
    }

    private Rect TransformRectToLocalDip(Rect screenPixels, Matrix fromDevice)
    {
        Point topLeft = fromDevice.Transform(new Point(screenPixels.Left, screenPixels.Top));
        Point bottomRight = fromDevice.Transform(new Point(screenPixels.Right, screenPixels.Bottom));
        return new Rect(
            topLeft.X - Left,
            topLeft.Y - Top,
            Math.Max(8, bottomRight.X - topLeft.X),
            Math.Max(8, bottomRight.Y - topLeft.Y));
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        if (!_isAnimating) return;

        double rawT = Math.Clamp(_stopwatch.Elapsed.TotalMilliseconds / _durationMs, 0.0, 1.0);
        double progress = _isRestore ? (1.0 - rawT) : rawT;

        UpdateMeshGeometry(progress);

        if (_materialBrush != null)
        {
            // Subtle dissolve as the image slips completely into/out of the dock icon
            double opacity = progress > 0.86
                ? Math.Clamp(1.0 - (progress - 0.86) / 0.14, 0.0, 1.0)
                : 1.0;
            _materialBrush.Opacity = opacity;
        }

        if (rawT >= 1.0)
        {
            CompositionTarget.Rendering -= OnRenderFrame;
            _isAnimating = false;
            _stopwatch.Stop();
            WarpModel.Material = null;
            WarpModel.BackMaterial = null;
            _materialBrush = null;
            Hide();

            var tcs = _activeTcs;
            _activeTcs = null;
            tcs?.TrySetResult(true);
        }
    }

    /// <summary>
    /// Computes macOS Genie (Magic Lamp) Bézier funnel mesh vertices for normalized progress p in [0, 1].
    /// p = 0 -> full window rectangle; p = 1 -> collapsed inside target dock icon coordinates.
    /// </summary>
    private void UpdateMeshGeometry(double p)
    {
        double winLeft = _windowRectDip.Left;
        double winRight = _windowRectDip.Right;
        double winTop = _windowRectDip.Top;
        double winBottom = _windowRectDip.Bottom;

        // Target funnel mouth matches the Dock icon's exact X/Y bounds
        double iconCenterX = _iconRectDip.Left + _iconRectDip.Width * 0.5;
        double iconHalfW = Math.Max(10.0, _iconRectDip.Width * 0.36);
        double iconLeft = iconCenterX - iconHalfW;
        double iconRight = iconCenterX + iconHalfW;
        double targetY = _iconRectDip.Top + _iconRectDip.Height * 0.45;

        // Phase 1: Form graceful curved funnel edges
        double funnelStrength = EaseOutCubic(Math.Clamp(p / 0.46, 0.0, 1.0));

        // Phase 2: Slide bottom edge first, then top edge chases down through the curved funnel
        double bottomSlide = EaseInOutCubic(Math.Clamp(p / 0.70, 0.0, 1.0));
        double topSlide = EaseInCubic(Math.Clamp((p - 0.20) / 0.80, 0.0, 1.0));

        double currentTopY = Lerp(winTop, targetY, topSlide);
        double currentBottomY = Lerp(winBottom, targetY, bottomSlide);

        double totalVerticalSpan = Math.Max(24.0, Math.Abs(targetY - winTop));
        double overlayH = Height;

        int idx = 0;
        for (int r = 0; r <= MeshRows; r++)
        {
            double v = (double)r / MeshRows;
            double y = Lerp(currentTopY, currentBottomY, v);

            // Normalized vertical position along the funnel between window top and dock icon Y
            double yNorm = Math.Clamp((y - winTop) / totalVerticalSpan, 0.0, 1.0);

            // Cubic Bézier S-curve gives the iconic smooth genie waist
            double sCurve = SmoothStep(yNorm);
            double genieCurve = Math.Pow(sCurve, 1.12);

            // Blend seamlessly to full icon width as top edge completes slide
            double edgeT = Lerp(genieCurve * funnelStrength, 1.0, topSlide * topSlide);

            double leftX = Lerp(winLeft, iconLeft, edgeT);
            double rightX = Lerp(winRight, iconRight, edgeT);
            double y3D = overlayH - y;

            for (int c = 0; c <= MeshCols; c++)
            {
                double u = (double)c / MeshCols;
                double x = Lerp(leftX, rightX, u);
                _pointBuffer[idx++] = new Point3D(x, y3D, 0);
            }
        }

        // Single collection swap triggers only one WPF render invalidation per frame
        WarpMesh.Positions = new Point3DCollection(_pointBuffer);
    }

    private static double Lerp(double a, double b, double t) => a + (b - a) * t;

    private static double SmoothStep(double t) => t * t * (3.0 - 2.0 * t);

    private static double EaseOutCubic(double t)
    {
        double inv = 1.0 - t;
        return 1.0 - inv * inv * inv;
    }

    private static double EaseInCubic(double t) => t * t * t;

    private static double EaseInOutCubic(double t) =>
        t < 0.5 ? 4.0 * t * t * t : 1.0 - Math.Pow(-2.0 * t + 2.0, 3.0) / 2.0;
}
