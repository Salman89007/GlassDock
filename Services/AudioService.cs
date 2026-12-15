using NAudio.CoreAudioApi;
using NAudio.CoreAudioApi.Interfaces;

namespace GlassDock.Services;

public sealed class AudioService : IMMNotificationClient, IDisposable
{
    private readonly object _sync = new();
    private MMDeviceEnumerator? _enumerator;
    private MMDevice? _device;
    private bool _disposed;

    public int VolumePercent { get; private set; }
    public bool IsMuted { get; private set; }

    public event Action<int, bool>? VolumeChanged;

    public AudioService()
    {
        try
        {
            _enumerator = new MMDeviceEnumerator();
            _enumerator.RegisterEndpointNotificationCallback(this);
            AttachDefaultEndpoint(raiseEvent: false);
        }
        catch
        {
            // Audio endpoint may be unavailable (e.g., headless system or no audio driver)
        }
    }

    private void AttachDefaultEndpoint(bool raiseEvent)
    {
        lock (_sync)
        {
            if (_disposed || _enumerator == null) return;

            DetachEndpoint();

            try
            {
                _device = _enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
                if (_device?.AudioEndpointVolume != null)
                {
                    VolumePercent = (int)Math.Round(_device.AudioEndpointVolume.MasterVolumeLevelScalar * 100f);
                    IsMuted = _device.AudioEndpointVolume.Mute;
                    _device.AudioEndpointVolume.OnVolumeNotification += OnVolumeNotification;

                    if (raiseEvent)
                        VolumeChanged?.Invoke(VolumePercent, IsMuted);
                }
            }
            catch
            {
                _device = null;
            }
        }
    }

    private void DetachEndpoint()
    {
        if (_device == null) return;
        try
        {
            _device.AudioEndpointVolume.OnVolumeNotification -= OnVolumeNotification;
        }
        catch
        {
            // Ignore COM detach errors
        }

        try
        {
            _device.Dispose();
        }
        catch
        {
            // Ignore dispose errors
        }
        _device = null;
    }

    private void OnVolumeNotification(AudioVolumeNotificationData data)
    {
        if (_disposed) return;

        int newVol = Math.Clamp((int)Math.Round(data.MasterVolume * 100f), 0, 100);
        bool newMuted = data.Muted;

        if (newVol == VolumePercent && newMuted == IsMuted)
            return;

        VolumePercent = newVol;
        IsMuted = newMuted;
        VolumeChanged?.Invoke(newVol, newMuted);
    }

    public void OnDefaultDeviceChanged(DataFlow flow, Role role, string defaultDeviceId)
    {
        if (flow == DataFlow.Render && role == Role.Multimedia)
        {
            AttachDefaultEndpoint(raiseEvent: false);
        }
    }

    public void OnDeviceStateChanged(string deviceId, DeviceState newState) { }
    public void OnDeviceAdded(string pwstrDeviceId) { }
    public void OnDeviceRemoved(string deviceId) { }
    public void OnPropertyValueChanged(string pwstrDeviceId, PropertyKey key) { }

    public void Dispose()
    {
        lock (_sync)
        {
            if (_disposed) return;
            _disposed = true;
            DetachEndpoint();

            if (_enumerator != null)
            {
                try
                {
                    _enumerator.UnregisterEndpointNotificationCallback(this);
                    _enumerator.Dispose();
                }
                catch
                {
                    // Ignore COM cleanup errors
                }
                _enumerator = null;
            }
        }
    }
}
