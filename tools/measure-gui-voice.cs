using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;

public static class CampfireGuiVoice
{
    private const int SampleRate = 48000;
    private const int SamplesPerWindow = 960;
    private const int WindowMilliseconds = 20;
    private const uint SilentBuffer = 2;
    private const uint DataDiscontinuity = 1;
    private const uint CaptureFlags = 0x80060000; // Autoconvert PCM, event callback and loopback.

    [StructLayout(LayoutKind.Sequential, Pack = 2)]
    private struct PcmFormat
    {
        public ushort Tag, Channels;
        public uint SamplesPerSecond, BytesPerSecond;
        public ushort BytesPerFrame, BitsPerSample, ExtraSize;
    }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct ActivationBlob
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public uint Length;
        [FieldOffset(16)] public IntPtr Data;
    }

    [ComImport, Guid("72a22d78-cde4-431d-b8cc-843a71199b6d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IActivationOperation
    {
        void GetActivateResult(out int activationResult, [MarshalAs(UnmanagedType.IUnknown)] out object audioInterface);
    }

    [ComImport, Guid("41d949ab-9862-444a-80f6-c261334da5eb"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IActivationHandler
    {
        void ActivateCompleted(IActivationOperation operation);
    }

    [ComImport, Guid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAgileObject { }

    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    private sealed class ActivationHandler : IActivationHandler, IAgileObject
    {
        public readonly ManualResetEvent Completed = new ManualResetEvent(false);
        public IAudioClient Client;
        public Exception Error;

        public void ActivateCompleted(IActivationOperation operation)
        {
            try
            {
                int result;
                object audioInterface;
                operation.GetActivateResult(out result, out audioInterface);
                Marshal.ThrowExceptionForHR(result);
                Client = (IAudioClient)audioInterface;
            }
            catch (Exception error) { Error = error; }
            finally { Completed.Set(); }
        }
    }

    [ComImport, Guid("1cb9ad4c-dbfa-4c32-b178-c2f568a703b2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioClient
    {
        void Initialize(int shareMode, uint flags, long duration, long period, ref PcmFormat format, IntPtr session);
        void GetBufferSize(out uint frames);
        void GetStreamLatency(out long latency);
        void GetCurrentPadding(out uint frames);
        [PreserveSig] int IsFormatSupported(int shareMode, IntPtr format, IntPtr closest);
        void GetMixFormat(out IntPtr format);
        void GetDevicePeriod(out long normal, out long minimum);
        void Start();
        void Stop();
        void Reset();
        void SetEventHandle(IntPtr samplesReady);
        void GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
    }

    [ComImport, Guid("c8adbd64-e71e-48a0-a4de-185c395cd317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioCapture
    {
        void GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong position, out ulong timestamp);
        void ReleaseBuffer(uint frames);
        void GetNextPacketSize(out uint frames);
    }

    [DllImport("Mmdevapi.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int ActivateAudioInterfaceAsync(
        string device, ref Guid iid, ref ActivationBlob activation,
        IActivationHandler handler, out IActivationOperation operation);

    public sealed class Report
    {
        public int ProcessId { get; set; }
        public double ObservedSeconds { get; set; }
        public int Markers { get; set; }
        public int ShortMarkers { get; set; }
        public int SameFrequencyPairs { get; set; }
        public int LargestMarkerIntervalMs { get; set; }
        public int LongestBreakInsideMarkerMs { get; set; }
        public int WasapiDiscontinuities { get; set; }
        public MarkerMeasurement[] MarkerDetails { get; set; }
    }

    public sealed class MarkerMeasurement
    {
        public int ObservedIndex { get; set; }
        public int FrequencyHz { get; set; }
        public int StartMs { get; set; }
        public int DurationMs { get; set; }
        public int MatchedMs { get; set; }
        public int MaxGapMs { get; set; }
    }

    private sealed class Marker
    {
        public int Frequency, Start, End, MatchedWindows, LongestBreak;
    }

    internal sealed class ToneMeter
    {
        private readonly List<int> windows = new List<int>();
        private readonly double[,] reference = new double[4, SamplesPerWindow];
        private int windowPosition;
        private double energy, lowReal, lowImaginary, highReal, highImaginary;

        public ToneMeter()
        {
            for (int index = 0; index < SamplesPerWindow; index++)
            {
                double phase = 2 * Math.PI * index / SampleRate;
                reference[0, index] = Math.Cos(780 * phase);
                reference[1, index] = Math.Sin(780 * phase);
                reference[2, index] = Math.Cos(1120 * phase);
                reference[3, index] = Math.Sin(1120 * phase);
            }
        }

        public void Record(double sample)
        {
            energy += sample * sample;
            lowReal += sample * reference[0, windowPosition];
            lowImaginary += sample * reference[1, windowPosition];
            highReal += sample * reference[2, windowPosition];
            highImaginary += sample * reference[3, windowPosition];
            if (++windowPosition != SamplesPerWindow) return;

            double lowPower = lowReal * lowReal + lowImaginary * lowImaginary;
            double highPower = highReal * highReal + highImaginary * highImaginary;
            bool matched = energy > 0.002 && 2 * Math.Max(lowPower, highPower) > 0.45 * SamplesPerWindow * energy;
            windows.Add(matched ? (lowPower >= highPower ? 780 : 1120) : 0);
            windowPosition = 0;
            energy = lowReal = lowImaginary = highReal = highImaginary = 0;
        }

        public Report Finish(uint processId, int discontinuities)
        {
            var markers = new List<Marker>();
            Marker current = null;
            for (int index = 0; index < windows.Count; index++)
            {
                int frequency = windows[index];
                if (frequency == 0) continue;
                if (current == null || current.Frequency != frequency || index - current.End > 18)
                {
                    current = new Marker { Frequency = frequency, Start = index, End = index };
                    markers.Add(current);
                }
                current.LongestBreak = Math.Max(current.LongestBreak, index - current.End - 1);
                current.End = index;
                current.MatchedWindows++;
            }
            var recognized = markers.Where(marker => marker.MatchedWindows >= 4).ToList();
            var report = new Report {
                ProcessId = (int)processId,
                ObservedSeconds = Math.Round(windows.Count * WindowMilliseconds / 1000.0, 2),
                Markers = recognized.Count,
                ShortMarkers = recognized.Count(marker => marker.MatchedWindows < 25),
                LongestBreakInsideMarkerMs = recognized.Count == 0 ? 0 : recognized.Max(marker => marker.LongestBreak) * WindowMilliseconds,
                WasapiDiscontinuities = discontinuities,
                MarkerDetails = recognized.Select((marker, index) => new MarkerMeasurement {
                    ObservedIndex = index + 1,
                    FrequencyHz = marker.Frequency,
                    StartMs = marker.Start * WindowMilliseconds,
                    DurationMs = (marker.End - marker.Start + 1) * WindowMilliseconds,
                    MatchedMs = marker.MatchedWindows * WindowMilliseconds,
                    MaxGapMs = marker.LongestBreak * WindowMilliseconds
                }).ToArray()
            };
            for (int index = 1; index < recognized.Count; index++)
            {
                int interval = (recognized[index].Start - recognized[index - 1].Start) * WindowMilliseconds;
                report.LargestMarkerIntervalMs = Math.Max(report.LargestMarkerIntervalMs, interval);
                if (recognized[index].Frequency == recognized[index - 1].Frequency) report.SameFrequencyPairs++;
            }
            return report;
        }
    }

    public static Report Measure(uint processId, int seconds)
    {
        Report result = null;
        Exception failure = null;
        var captureThread = new Thread(() => {
            try { result = Capture(processId, seconds); }
            catch (Exception error) { failure = error; }
        });
        captureThread.SetApartmentState(ApartmentState.MTA);
        captureThread.IsBackground = true;
        captureThread.Start();
        if (!captureThread.Join(TimeSpan.FromSeconds(seconds + 12))) throw new TimeoutException("Audio measurement timed out");
        if (failure != null) throw new InvalidOperationException("Test GUI audio measurement failed", failure);
        return result;
    }

    private static Report Capture(uint processId, int seconds)
    {
        IntPtr parameters = Marshal.AllocHGlobal(12);
        var handler = new ActivationHandler();
        IActivationOperation operation = null;
        IAudioClient audio = null;
        IAudioCapture receiver = null;
        try
        {
            Marshal.WriteInt32(parameters, 0, 1); // Process-loopback activation.
            Marshal.WriteInt32(parameters, 4, checked((int)processId));
            Marshal.WriteInt32(parameters, 8, 0); // Include the target process tree.
            var blob = new ActivationBlob { Type = 65, Length = 12, Data = parameters };
            var audioInterface = typeof(IAudioClient).GUID;
            Marshal.ThrowExceptionForHR(ActivateAudioInterfaceAsync(@"VAD\Process_Loopback", ref audioInterface, ref blob, handler, out operation));
            if (!handler.Completed.WaitOne(8000)) throw new TimeoutException("Audio activation timed out");
            if (handler.Error != null) throw handler.Error;
            audio = handler.Client;

            var format = new PcmFormat {
                Tag = 1, Channels = 2, SamplesPerSecond = SampleRate,
                BytesPerSecond = SampleRate * 4, BytesPerFrame = 4, BitsPerSample = 16
            };
            audio.Initialize(0, CaptureFlags, 0, 0, ref format, IntPtr.Zero);
            var captureInterface = typeof(IAudioCapture).GUID;
            object service;
            audio.GetService(ref captureInterface, out service);
            receiver = (IAudioCapture)service;

            using (var samplesReady = new AutoResetEvent(false))
            {
                audio.SetEventHandle(samplesReady.SafeWaitHandle.DangerousGetHandle());
                audio.Start();
                try
                {
                    Console.WriteLine("READY {0:O}", DateTime.UtcNow);
                    return ReadSamples(processId, seconds, samplesReady, receiver);
                }
                finally { audio.Stop(); }
            }
        }
        finally
        {
            if (receiver != null) Marshal.ReleaseComObject(receiver);
            if (audio != null) Marshal.ReleaseComObject(audio);
            if (operation != null) Marshal.ReleaseComObject(operation);
            if (handler.Completed.WaitOne(0)) handler.Completed.Dispose();
            Marshal.FreeHGlobal(parameters);
        }
    }

    private static Report ReadSamples(uint processId, int seconds, AutoResetEvent samplesReady, IAudioCapture receiver)
    {
        var timer = Stopwatch.StartNew();
        var meter = new ToneMeter();
        int discontinuities = 0;
        short[] samples = new short[4096];
        while (timer.Elapsed.TotalSeconds < seconds)
        {
            samplesReady.WaitOne(50);
            uint remaining;
            receiver.GetNextPacketSize(out remaining);
            while (remaining > 0)
            {
                IntPtr source;
                uint frames, flags;
                ulong position, timestamp;
                receiver.GetBuffer(out source, out frames, out flags, out position, out timestamp);
                try
                {
                    if ((flags & DataDiscontinuity) != 0) discontinuities++;
                    if ((flags & SilentBuffer) != 0)
                    {
                        for (int frame = 0; frame < frames; frame++) meter.Record(0);
                    }
                    else
                    {
                        int required = checked((int)frames * 2);
                        if (samples.Length < required) samples = new short[required];
                        Marshal.Copy(source, samples, 0, required);
                        for (int sample = 0; sample < required; sample += 2)
                            meter.Record((samples[sample] + samples[sample + 1]) / 65536.0);
                    }
                }
                finally { receiver.ReleaseBuffer(frames); }
                receiver.GetNextPacketSize(out remaining);
            }
        }
        return meter.Finish(processId, discontinuities);
    }
}
