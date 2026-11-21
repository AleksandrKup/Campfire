using System;

public static class CampfireGuiVoiceCalibration
{
    private const int SampleRate = 48000;

    private sealed class Pulse
    {
        public readonly int Frequency;
        public readonly int DurationMs;
        public readonly int GapStartMs;
        public readonly int GapDurationMs;

        public Pulse(int frequency, int durationMs = 700, int gapStartMs = 0, int gapDurationMs = 0)
        {
            Frequency = frequency;
            DurationMs = durationMs;
            GapStartMs = gapStartMs;
            GapDurationMs = gapDurationMs;
        }

        public double Sample(int index)
        {
            double milliseconds = index * 1000.0 / SampleRate;
            bool silent = Frequency == 0 || milliseconds < 20 || milliseconds >= 20 + DurationMs;
            bool gap = milliseconds >= GapStartMs && milliseconds < GapStartMs + GapDurationMs;
            return silent || gap ? 0 : 0.08 * Math.Sin(2 * Math.PI * Frequency * index / SampleRate);
        }
    }

    private static CampfireGuiVoice.Report Measure(params Pulse[] pulses)
    {
        var meter = new CampfireGuiVoice.ToneMeter();
        foreach (Pulse pulse in pulses)
        {
            for (int index = 0; index < SampleRate; index++)
                meter.Record(pulse.Sample(index));
        }
        return meter.Finish(0, 0);
    }

    private static void Verify(bool condition, string scenario)
    {
        if (!condition) throw new InvalidOperationException("Unexpected calibration result: " + scenario);
    }

    public static void Run()
    {
        var low = new Pulse(780);
        var high = new Pulse(1120);
        var silent = new Pulse(0);

        var normal = Measure(low, high, low, high);
        Verify(normal.Markers == 4 && normal.ShortMarkers == 0 && normal.SameFrequencyPairs == 0
            && normal.LargestMarkerIntervalMs == 1000 && normal.LongestBreakInsideMarkerMs == 0, "normal sequence");
        for (int index = 0; index < normal.MarkerDetails.Length; index++)
        {
            var marker = normal.MarkerDetails[index];
            Verify(marker.ObservedIndex == index + 1 && marker.FrequencyHz == (index % 2 == 0 ? 780 : 1120)
                && marker.StartMs == 20 + index * 1000 && marker.DurationMs == 700
                && marker.MatchedMs == 700 && marker.MaxGapMs == 0, "normal marker details");
        }

        Verify(Measure(silent).Markers == 0, "silence");
        Verify(Measure(new Pulse(650)).Markers == 0, "unrelated frequency");

        var shortPulse = Measure(new Pulse(780, 360));
        Verify(shortPulse.Markers == 1 && shortPulse.ShortMarkers == 1
            && shortPulse.MarkerDetails[0].MatchedMs == 360, "truncated marker");

        var interrupted = Measure(new Pulse(1120, 700, 300, 120));
        Verify(interrupted.Markers == 1 && interrupted.MarkerDetails[0].DurationMs == 700
            && interrupted.MarkerDetails[0].MatchedMs == 580
            && interrupted.LongestBreakInsideMarkerMs == 120
            && interrupted.MarkerDetails[0].MaxGapMs == 120, "interruption inside a marker");

        var missing = Measure(low, high, silent, high);
        Verify(missing.Markers == 3 && missing.SameFrequencyPairs == 1
            && missing.LargestMarkerIntervalMs == 2000
            && missing.MarkerDetails[2].StartMs == 3020, "missing marker");
    }
}
