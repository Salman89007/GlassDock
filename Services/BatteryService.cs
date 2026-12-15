using System.Windows.Threading;
using GlassDock.Models;
using GlassDock.Native;
using Microsoft.Win32;

namespace GlassDock.Services;

public sealed class BatteryService : IDisposable
{
    private readonly DispatcherTimer _pollTimer;
    private bool _hasInitialized;
    private bool _hasBattery;
    private bool _lastAcOnline;
    private int _lastPercent;
    private bool _warned20;
    private bool _warned10;
    private bool _disposed;

    public bool HasBattery => _hasBattery;
    public bool IsCharging => _lastAcOnline;
    public int BatteryPercent => _lastPercent;

    public event Action<BatteryAlertEventArgs>? BatteryAlert;

    public BatteryService()
    {
        ReadStatus(emitAlerts: false);

        SystemEvents.PowerModeChanged += OnPowerModeChanged;

        _pollTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromSeconds(15)
        };
        _pollTimer.Tick += (_, _) => ReadStatus(emitAlerts: true);
        _pollTimer.Start();
    }

    private void OnPowerModeChanged(object? sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode == PowerModes.StatusChange)
        {
            ReadStatus(emitAlerts: true);
        }
    }

    private void ReadStatus(bool emitAlerts)
    {
        if (_disposed) return;

        if (!Win32Native.GetSystemPowerStatus(out var status))
            return;

        // 128 = No system battery (desktop PC)
        bool hasBattery = (status.BatteryFlag & 128) == 0 && status.BatteryLifePercent <= 100;
        _hasBattery = hasBattery;

        if (!hasBattery)
            return;

        bool acOnline = status.ACLineStatus == 1;
        int percent = status.BatteryLifePercent;

        if (!_hasInitialized)
        {
            _hasInitialized = true;
            _lastAcOnline = acOnline;
            _lastPercent = percent;
            _warned20 = percent <= 20;
            _warned10 = percent <= 10;
            return;
        }

        bool powerStateChanged = acOnline != _lastAcOnline;
        _lastAcOnline = acOnline;
        _lastPercent = percent;

        if (!emitAlerts)
            return;

        if (powerStateChanged)
        {
            if (acOnline)
            {
                _warned20 = false;
                _warned10 = false;
                BatteryAlert?.Invoke(new BatteryAlertEventArgs(
                    "Charging",
                    $"{percent}% · Power Connected",
                    percent,
                    IsCharging: true,
                    IsLowBattery: false));
            }
            else
            {
                BatteryAlert?.Invoke(new BatteryAlertEventArgs(
                    "On Battery",
                    $"{percent}% Remaining",
                    percent,
                    IsCharging: false,
                    IsLowBattery: percent <= 20));
            }
            return;
        }

        if (!acOnline)
        {
            if (percent <= 10 && !_warned10)
            {
                _warned10 = true;
                _warned20 = true;
                BatteryAlert?.Invoke(new BatteryAlertEventArgs(
                    "Critical Battery",
                    $"{percent}% · Connect Charger",
                    percent,
                    IsCharging: false,
                    IsLowBattery: true));
            }
            else if (percent <= 20 && !_warned20)
            {
                _warned20 = true;
                BatteryAlert?.Invoke(new BatteryAlertEventArgs(
                    "Low Battery",
                    $"{percent}% Remaining",
                    percent,
                    IsCharging: false,
                    IsLowBattery: true));
            }
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _pollTimer.Stop();
        SystemEvents.PowerModeChanged -= OnPowerModeChanged;
    }
}
