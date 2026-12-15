using System.Diagnostics;

namespace GlassDock.Services;

/// <summary>
/// Frame-rate independent exponential decay & second-order spring physics helpers
/// designed for vsync-locked CompositionTarget.Rendering loops (60-240 Hz).
/// </summary>
public static class SpringPhysics
{
    /// <summary>
    /// Exponential-decay smoothing: current += (target - current) * (1 - Exp(-speed * dt)).
    /// Returns true if the value is still moving above epsilon.
    /// </summary>
    public static bool StepExponential(ref double current, double target, double speed, double dt, double epsilon = 0.001)
    {
        double diff = target - current;
        if (Math.Abs(diff) <= epsilon)
        {
            current = target;
            return false;
        }

        double alpha = 1.0 - Math.Exp(-speed * dt);
        current += diff * alpha;

        if (Math.Abs(target - current) <= epsilon)
        {
            current = target;
            return false;
        }

        return true;
    }

    /// <summary>
    /// Smooth cosine S-curve (0 -> 1) with zero derivative at both endpoints.
    /// </summary>
    public static double CosineSCurve(double t)
    {
        t = Math.Clamp(t, 0.0, 1.0);
        return 0.5 - 0.5 * Math.Cos(Math.PI * t);
    }

    /// <summary>
    /// Smooth Gaussian-cosine bell for macOS-style dock icon magnification.
    /// </summary>
    public static double DockBellCurve(double distance, double radius)
    {
        if (distance >= radius || radius <= 0.001)
            return 0.0;

        double normalized = distance / radius;
        double cosine = 0.5 * (1.0 + Math.Cos(Math.PI * normalized));
        double gaussian = Math.Exp(-3.2 * normalized * normalized);
        // Blend cosine (clean zero at radius boundary) with Gaussian (tighter peak around cursor)
        return cosine * (0.65 + 0.35 * gaussian);
    }
}

/// <summary>
/// Second-order damped harmonic spring supporting subtle Apple-style bounce/overshoot
/// when dampingRatio &lt; 1.0, or critically-damped motion when dampingRatio == 1.0.
/// </summary>
public sealed class DampedSpring
{
    public double Value { get; set; }
    public double Velocity { get; set; }
    public double Target { get; set; }
    public double Stiffness { get; set; }
    public double Damping { get; set; }

    public DampedSpring(double initialValue, double stiffness = 260.0, double dampingRatio = 0.82)
    {
        Value = initialValue;
        Target = initialValue;
        Stiffness = stiffness;
        // Critical damping = 2 * sqrt(k)
        Damping = 2.0 * Math.Sqrt(stiffness) * dampingRatio;
    }

    public void Configure(double stiffness, double dampingRatio)
    {
        Stiffness = stiffness;
        Damping = 2.0 * Math.Sqrt(stiffness) * dampingRatio;
    }

    public void Snap(double value)
    {
        Value = value;
        Target = value;
        Velocity = 0.0;
    }

    /// <summary>
    /// Advances the spring by dt seconds using semi-implicit Euler sub-stepping for stability.
    /// Returns true if still in motion.
    /// </summary>
    public bool Step(double dt, double posEpsilon = 0.05, double velEpsilon = 0.25)
    {
        if (Math.Abs(Target - Value) <= posEpsilon && Math.Abs(Velocity) <= velEpsilon)
        {
            Value = Target;
            Velocity = 0.0;
            return false;
        }

        // Sub-step if frame time is unusually long (>16ms) to keep spring numerically stable
        int subSteps = dt > 0.018 ? 2 : 1;
        double h = Math.Min(dt, 0.05) / subSteps;

        for (int i = 0; i < subSteps; i++)
        {
            double force = (Target - Value) * Stiffness;
            double damper = -Velocity * Damping;
            Velocity += (force + damper) * h;
            Value += Velocity * h;
        }

        if (Math.Abs(Target - Value) <= posEpsilon && Math.Abs(Velocity) <= velEpsilon)
        {
            Value = Target;
            Velocity = 0.0;
            return false;
        }

        return true;
    }
}

/// <summary>
/// Shared live performance telemetry updated by vsync render loops and read by the Dashboard.
/// </summary>
public static class RenderTelemetry
{
    private static readonly Stopwatch Clock = Stopwatch.StartNew();
    private static double _lastDockFrameMs;
    private static double _lastIslandFrameMs;
    private static double _lastLampFrameMs;
    private static double _smoothedFps;

    public static bool IsAnyAnimationActive =>
        (Clock.Elapsed.TotalMilliseconds - _lastDockFrameMs) < 180 ||
        (Clock.Elapsed.TotalMilliseconds - _lastIslandFrameMs) < 180 ||
        (Clock.Elapsed.TotalMilliseconds - _lastLampFrameMs) < 180;

    public static double CurrentFps => IsAnyAnimationActive ? _smoothedFps : 0.0;

    public static void RecordFrame(string source, double dtSeconds)
    {
        double now = Clock.Elapsed.TotalMilliseconds;
        switch (source)
        {
            case "Dock": _lastDockFrameMs = now; break;
            case "Island": _lastIslandFrameMs = now; break;
            case "Lamp": _lastLampFrameMs = now; break;
        }

        if (dtSeconds > 0.0005 && dtSeconds < 0.25)
        {
            double instantFps = 1.0 / dtSeconds;
            _smoothedFps = _smoothedFps <= 1.0
                ? instantFps
                : _smoothedFps * 0.85 + instantFps * 0.15;
        }
    }
}
