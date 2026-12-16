use std::f64::consts::PI;
use std::time::Instant;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

#[derive(Debug, Clone, Copy)]
pub struct DampedSpring {
    pub value: f64,
    pub velocity: f64,
    pub target: f64,
    pub stiffness: f64,
    pub damping: f64,
}

impl DampedSpring {
    pub fn new(initial: f64, stiffness: f64, damping: f64) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn configure(&mut self, stiffness: f64, damping: f64) {
        self.stiffness = stiffness;
        self.damping = damping;
    }

    pub fn snap(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn is_settled(&self, pos_eps: f64, vel_eps: f64) -> bool {
        (self.target - self.value).abs() <= pos_eps && self.velocity.abs() <= vel_eps
    }

    /// Advances the damped harmonic oscillator by `dt` seconds.
    /// Returns `true` if still animating, `false` once settled and snapped to `target`.
    pub fn step(&mut self, dt: f64, pos_eps: f64, vel_eps: f64) -> bool {
        let clamped_dt = dt.clamp(0.0, 0.05);
        if clamped_dt <= 0.0 {
            return !self.is_settled(pos_eps, vel_eps);
        }

        // Sub-step to guarantee numerical stability even with stiff springs or low FPS
        let max_sub_dt = 1.0 / 240.0;
        let steps = (clamped_dt / max_sub_dt).ceil().max(1.0) as u32;
        let sub_dt = clamped_dt / f64::from(steps);

        for _ in 0..steps {
            let displacement = self.value - self.target;
            let force = -self.stiffness * displacement - self.damping * self.velocity;
            self.velocity += force * sub_dt;
            self.value += self.velocity * sub_dt;
        }

        if self.is_settled(pos_eps, vel_eps) {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Frame-rate-independent exponential smoothing toward `target`.
/// Returns `true` while still moving, `false` once snapped within `eps`.
pub fn step_exponential(current: &mut f64, target: f64, speed: f64, dt: f64, eps: f64) -> bool {
    let diff = target - *current;
    if diff.abs() <= eps {
        *current = target;
        return false;
    }

    let clamped_dt = dt.clamp(0.0, 0.05);
    let factor = 1.0 - (-speed * clamped_dt).exp();
    *current += diff * factor;

    if (target - *current).abs() <= eps {
        *current = target;
        false
    } else {
        true
    }
}

/// Smooth macOS Genie cosine S-curve mapping [0, 1] -> [0, 1] with zero slope at endpoints.
pub fn cosine_s_curve(t: f64) -> f64 {
    let clamped = t.clamp(0.0, 1.0);
    0.5 - 0.5 * (PI * clamped).cos()
}

/// Smooth Gaussian-cosine bell curve for macOS Dock icon magnification.
/// Returns 1.0 at `dist = 0.0` and smoothly decays to 0.0 at `|dist| >= radius`.
pub fn dock_bell_curve(dist: f64, radius: f64) -> f64 {
    if radius <= 0.0 {
        return 0.0;
    }
    let d = dist.abs();
    if d >= radius {
        return 0.0;
    }
    let normalized = d / radius;
    let cos_term = 0.5 * (1.0 + (PI * normalized).cos());
    let gauss_term = (-2.2 * normalized * normalized).exp();
    (0.65 * cos_term + 0.35 * gauss_term).clamp(0.0, 1.0)
}

#[derive(Debug, Clone)]
pub struct RenderTelemetry {
    smoothed_fps: f64,
    last_mem_sample: Instant,
    cached_working_set_mb: f64,
}

impl Default for RenderTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderTelemetry {
    pub fn new() -> Self {
        Self {
            smoothed_fps: 60.0,
            last_mem_sample: Instant::now(),
            cached_working_set_mb: Self::working_set_mb(),
        }
    }

    pub fn record_frame(&mut self, dt_secs: f64) {
        if dt_secs > 0.0005 && dt_secs < 0.5 {
            let instant_fps = (1.0 / dt_secs).clamp(1.0, 240.0);
            self.smoothed_fps = self.smoothed_fps * 0.88 + instant_fps * 0.12;
        }
        if self.last_mem_sample.elapsed().as_millis() >= 1000 {
            self.cached_working_set_mb = Self::working_set_mb();
            self.last_mem_sample = Instant::now();
        }
    }

    pub fn fps(&self) -> f64 {
        self.smoothed_fps
    }

    pub fn cached_working_set_mb(&self) -> f64 {
        self.cached_working_set_mb
    }

    pub fn working_set_mb() -> f64 {
        unsafe {
            let mut counters = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            if GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
            .is_ok()
            {
                counters.WorkingSetSize as f64 / (1024.0 * 1024.0)
            } else {
                0.0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_to_target() {
        let mut s = DampedSpring::new(0.0, 260.0, 26.0);
        s.target = 100.0;
        let mut active = true;
        for _ in 0..240 {
            active = s.step(1.0 / 60.0, 0.05, 0.05);
            if !active {
                break;
            }
        }
        assert!(!active);
        assert_eq!(s.value, 100.0);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn exponential_step_converges() {
        let mut val = 0.0;
        for _ in 0..120 {
            if !step_exponential(&mut val, 1.0, 18.0, 1.0 / 60.0, 0.001) {
                break;
            }
        }
        assert_eq!(val, 1.0);
    }

    #[test]
    fn curves_behave_smoothly() {
        assert!((cosine_s_curve(0.0) - 0.0).abs() < 1e-9);
        assert!((cosine_s_curve(0.5) - 0.5).abs() < 1e-9);
        assert!((cosine_s_curve(1.0) - 1.0).abs() < 1e-9);

        assert!((dock_bell_curve(0.0, 2.8) - 1.0).abs() < 1e-9);
        assert_eq!(dock_bell_curve(2.8, 2.8), 0.0);
        assert!(dock_bell_curve(1.0, 2.8) > dock_bell_curve(2.0, 2.8));
    }
}
