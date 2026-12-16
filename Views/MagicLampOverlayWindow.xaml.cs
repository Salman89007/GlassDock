using System.Diagnostics;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Media.Media3D;
using GlassDock.Native;
using GlassDock.Services;

namespace GlassDock.Views;

public partial class MagicLampOverlayWindow : Window
{
    static MagicLampOverlayWindow()
    {
        // Permanently lock Background/Border to null so WPF-UI can never paint an opaque backdrop on the overlay.
        BackgroundProperty.OverrideMetadata(
            typeof(MagicLampOverlayWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderBrushProperty.OverrideMetadata(
            typeof(MagicLampOverlayWindow),
            new FrameworkPropertyMetadata(null, static (_, _) => null));
        BorderThicknessProperty.OverrideMetadata(
            typeof(MagicLampOverlayWindow),
            new FrameworkPropertyMetadata(new Thickness(0), static (_, _) => new Thickness(0)));
    }

    // High-resolution 24x24 GPU mesh (625 vertices, 1,152 triangles) for razor-smooth curved Genie edges
    private const int MeshCols = 24;
    private const int MeshRows = 24;

    private readonly Point3D[] _pointBuffer = new Point3D[(MeshCols + 1) * (MeshRows + 1)];
    private readonly Stopwatch _stopwatch = new();

    private Rect _windowRectDip;
    private Rect _iconRectDip;
    private double _durationMs;
    private double _curveTension;
    private bool _isRestore;
    private bool _isAnimating;
    private double _lastSeconds;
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
        int durationMs,
        double curveTension = 1.0)
    {
        CancelCurrentAnimation();

        // Span entire virtual screen so multi-monitor windows animate cleanly into the Dock
        Left = SystemParameters.VirtualScreenLeft;
        Top = SystemParameters.VirtualScreenTop;
        Width = SystemParameters.VirtualScreenWidth;
        Height = SystemParameters.VirtualScreenHeight;

        Show();
        WindowBlurHelper.EnsureTopmostNoActivate(this);

        // Convert Win32 physical pixel rects accurately to PerMonitorV2 overlay-local DIP coordinates
        var source = PresentationSource.FromVisual(this);
        Matrix fromDevice = source?.CompositionTarget?.TransformFromDevice ?? Matrix.Identity;

        _windowRectDip = TransformRectToLocalDip(windowScreenPixels, fromDevice);
        _iconRectDip = TransformRectToLocalDip(iconScreenPixels, fromDevice);
        _durationMs = Math.Clamp(durationMs, 160, 1200);
        _curveTension = Math.Clamp(curveTension, 0.7, 1.5);
        _isRestore = isRestore;

        OrthoCamera.Position = new Point3D(Width / 2.0, Height / 2.0, 1000);
        OrthoCamera.Width = Width;

        _materialBrush = new ImageBrush(snapshot)
        {
            Stretch = Stretch.Fill,
            TileMode = TileMode.None,
            ViewportUnits = BrushMappingMode.RelativeToBoundingBox,
            Opacity = isRestore ? 0.05 : 1.0
        };
        RenderOptions.SetBitmapScalingMode(_materialBrush, BitmapScalingMode.HighQuality);

        var mat = new DiffuseMaterial(_materialBrush);
        WarpModel.Material = mat;
        WarpModel.BackMaterial = mat;

        // Draw frame 0 synchronously so there is zero flash when hiding/restoring the real HWND
        UpdateMeshGeometry(isRestore ? 1.0 : 0.0);

        _activeTcs = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _isAnimating = true;
        _lastSeconds = 0.0;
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
            Math.Max(12, bottomRight.X - topLeft.X),
            Math.Max(12, bottomRight.Y - topLeft.Y));
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        if (!_isAnimating) return;

        double elapsedSec = _stopwatch.Elapsed.TotalSeconds;
        double dt = Math.Clamp(elapsedSec - _lastSeconds, 0.001, 0.05);
        _lastSeconds = elapsedSec;
        RenderTelemetry.RecordFrame("Lamp", dt);

        double rawT = Math.Clamp((elapsedSec * 1000.0) / _durationMs, 0.0, 1.0);
        double progress = _isRestore ? (1.0 - rawT) : rawT;

        UpdateMeshGeometry(progress);

        if (_materialBrush != null)
        {
            double opacity = progress > 0.90
                ? Math.Clamp(1.0 - (progress - 0.90) / 0.10, 0.0, 1.0)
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
    /// Authentic two-phase macOS Genie (Magic Lamp) mesh deformation:
    /// - Phase 1 (0%–45%): Forms cosine S-curve funnel rails (0.5 - 0.5 * cos(pi * t)) tapering to the Dock icon X/Y bounds.
    /// - Phase 2 (35%–100%): Slides the window cleanly through those curved rails while progressively collapsing the top edge.
    /// </summary>
    private void UpdateMeshGeometry(double p)
    {
        double winLeft = _windowRectDip.Left;
        double winRight = _windowRectDip.Right;
        double winTop = _windowRectDip.Top;
        double winBottom = _windowRectDip.Bottom;

        double iconCenterX = _iconRectDip.Left + _iconRectDip.Width * 0.5;
        double iconHalfW = Math.Max(10.0, _iconRectDip.Width * 0.38);
        double iconLeft = iconCenterX - iconHalfW;
        double iconRight = iconCenterX + iconHalfW;
        double targetY = _iconRectDip.Top + _iconRectDip.Height * 0.42;

        // Phase 1 (0% -> 45%): Funnel cosine S-curve formation
        double phase1Raw = Math.Clamp(p / 0.45, 0.0, 1.0);
        double funnelStrength = SpringPhysics.CosineSCurve(phase1Raw);

        // Phase 2 (35% -> 100%): Vertical liquid slide through the curved funnel
        double bottomSlide = SpringPhysics.CosineSCurve(Math.Clamp((p - 0.12) / 0.60, 0.0, 1.0));
        double topSlide = EaseInOutCubic(Math.Clamp((p - 0.35) / 0.65, 0.0, 1.0));

        double currentTopY = Lerp(winTop, targetY, topSlide);
        double currentBottomY = Lerp(winBottom, targetY, bottomSlide);

        double totalSpan = Math.Max(32.0, targetY - winTop);
        double overlayH = Height;

        int idx = 0;
        for (int r = 0; r <= MeshRows; r++)
        {
            double v = (double)r / MeshRows;
            double yBase = Lerp(currentTopY, currentBottomY, v);

            // Normalized vertical position along the fixed funnel from winTop down to targetY
            double yNorm = Math.Clamp((yBase - winTop) / totalSpan, 0.0, 1.0);

            // Exact cosine S-curve: 0.5 - 0.5 * cos(pi * t)
            double cosineS = 0.5 - 0.5 * Math.Cos(Math.PI * yNorm);
            double shapedCurve = Math.Pow(cosineS, _curveTension);

            // Blend seamlessly from cosine funnel during Phase 1/2 to exact icon bounds at p = 1
            double edgeT = Lerp(shapedCurve * funnelStrength, 1.0, topSlide * topSlide * topSlide);

            double leftX = Lerp(winLeft, iconLeft, edgeT);
            double rightX = Lerp(winRight, iconRight, edgeT);

            // Subtle inward vertical arch at the funnel neck for realistic glass-suction feel
            double neckFactor = Math.Sin(Math.PI * yNorm) * funnelStrength * (1.0 - topSlide * 0.8);

            for (int c = 0; c <= MeshCols; c++)
            {
                double u = (double)c / MeshCols;
                double x = Lerp(leftX, rightX, u);

                // Gentle parabolic dip in the center of the funnel neck
                double centerWeight = Math.Sin(Math.PI * u);
                double yDip = neckFactor * centerWeight * 10.0;
                double y3D = overlayH - Math.Min(targetY + 4.0, yBase + yDip);

                _pointBuffer[idx++] = new Point3D(x, y3D, 0);
            }
        }

        // Single atomic swap triggers one WPF render update per vsync frame
        WarpMesh.Positions = new Point3DCollection(_pointBuffer);
    }

    private static double Lerp(double a, double b, double t) => a + (b - a) * t;

    private static double EaseInOutCubic(double t) =>
        t < 0.5 ? 4.0 * t * t * t : 1.0 - Math.Pow(-2.0 * t + 2.0, 3.0) / 2.0;
}
