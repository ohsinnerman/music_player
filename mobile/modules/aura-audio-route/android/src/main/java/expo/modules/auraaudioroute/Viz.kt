package expo.modules.auraaudioroute

import android.media.audiofx.Visualizer
import android.os.SystemClock
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Data for the player's visualizer.
 *
 * Two sources, never song recognition — only the sound itself:
 *  - **Aura**: the samples Aura's own sound stage hands to the speaker (after
 *    EQ / ReplayGain / downmix), kept in a ring buffer with their timestamps and
 *    read at the current *playout* position, so the picture matches what you hear
 *    rather than what was just decoded (the output buffer runs ~100–400 ms ahead).
 *  - **Phone**: Android's system Visualizer on the output mix (session 0) — the
 *    sound of whatever app is playing (Apple Music, Spotify…), low resolution,
 *    ~20 captures a second. Optional; needs the RECORD_AUDIO permission.
 *
 * [frame] does the analysis on the caller's thread (JS, ~60×/s): a 2048-point
 * FFT, 24 log-spaced bands with fast-attack / slow-release smoothing, overall
 * level, bass / mid / high and a "kick" envelope from bass flux.
 */
object Viz {
  const val BANDS = 24
  private const val N = 2048
  private const val RING = 1 shl 17 // mono samples: 0.68 s at 192 kHz, 2.7 s at 48 kHz

  /* ───── Aura feed (written on the playback thread) ───── */
  private val ring = FloatArray(RING)
  private var written = 0L // total mono samples ever written
  @Volatile private var feedRate = 48000
  @Volatile private var endUs = 0L // media time just after the last written sample
  @Volatile private var playheadUs = Long.MIN_VALUE
  @Volatile private var playheadAt = 0L
  @Volatile private var lastFeedAt = 0L
  private val lock = Any()

  /** Interleaved float frames that are about to be played, starting at [ptsUs]. */
  fun feed(data: FloatArray, frames: Int, ch: Int, rate: Int, ptsUs: Long) {
    synchronized(lock) {
      if (rate != feedRate) {
        feedRate = rate
        written = 0
      }
      var w = written
      for (f in 0 until frames) {
        var s = 0f
        val o = f * ch
        for (c in 0 until ch) s += data[o + c]
        ring[(w and (RING - 1).toLong()).toInt()] = s / ch
        w++
      }
      written = w
      endUs = ptsUs + frames * 1_000_000L / rate
      lastFeedAt = SystemClock.elapsedRealtimeNanos()
    }
  }

  /** The sink's playout position (media time), from the playback thread. */
  fun playhead(us: Long) {
    if (us == Long.MIN_VALUE) return
    playheadUs = us
    playheadAt = SystemClock.elapsedRealtimeNanos()
  }

  /** Seek / stop: drop the buffered samples. */
  fun flush() {
    synchronized(lock) {
      written = 0
      endUs = 0
    }
    playheadUs = Long.MIN_VALUE
  }

  /* ───── Phone feed (system output mix) ───── */
  private var system: Visualizer? = null
  @Volatile private var sysFft: ByteArray? = null
  @Volatile private var sysWave: ByteArray? = null
  @Volatile private var sysRate = 44100
  @Volatile private var sysAt = 0L

  /** "on", or why it couldn't start ("unsupported: …"). Needs RECORD_AUDIO already granted. */
  fun systemMix(enable: Boolean): String {
    if (!enable) {
      try {
        system?.setEnabled(false)
        system?.release()
      } catch (e: Exception) {
        // already gone
      }
      system = null
      sysFft = null
      sysWave = null
      return "off"
    }
    if (system != null) return "on"
    return try {
      val v = Visualizer(0)
      v.setEnabled(false)
      val range = Visualizer.getCaptureSizeRange()
      v.setCaptureSize(min(1024, range[1]))
      sysRate = max(8000, v.samplingRate / 1000)
      v.setDataCaptureListener(
        object : Visualizer.OnDataCaptureListener {
          override fun onWaveFormDataCapture(vis: Visualizer?, waveform: ByteArray?, samplingRate: Int) {
            if (waveform == null) return
            sysWave = waveform.copyOf()
            sysRate = max(8000, samplingRate / 1000)
            sysAt = SystemClock.elapsedRealtimeNanos()
          }
          override fun onFftDataCapture(vis: Visualizer?, fft: ByteArray?, samplingRate: Int) {
            if (fft == null) return
            sysFft = fft.copyOf()
            sysRate = max(8000, samplingRate / 1000)
            sysAt = SystemClock.elapsedRealtimeNanos()
          }
        },
        Visualizer.getMaxCaptureRate(),
        true,
        true,
      )
      v.setEnabled(true)
      system = v
      "on"
    } catch (e: Throwable) {
      system = null
      "unsupported: ${e.message ?: e.javaClass.simpleName}"
    }
  }

  /* ───── Analysis ───── */
  private val window = FloatArray(N) { (0.5 - 0.5 * cos(2 * PI * it / (N - 1))).toFloat() }
  private val re = FloatArray(N)
  private val im = FloatArray(N)
  private val mag = FloatArray(N / 2)
  private val bands = FloatArray(BANDS)
  private var level = 0f
  private var bass = 0f
  private var mid = 0f
  private var high = 0f
  private var kick = 0f
  private var prevBass = 0f
  private var bassAvg = 0f
  private var lastFrame = 0L

  /** Band edges in Hz, 40 Hz – 16 kHz, logarithmic. */
  private val edges = DoubleArray(BANDS + 1) { 40.0 * (16000.0 / 40.0).pow(it.toDouble() / BANDS) }

  /**
   * [source(0 none, 1 Aura, 2 phone), level, bass, mid, high, kick, band0…band23], all 0–1.
   * Without fresh sound everything falls back towards 0, so the picture settles.
   */
  fun frame(): FloatArray {
    val now = SystemClock.elapsedRealtimeNanos()
    val dt = if (lastFrame == 0L) 1f / 60 else min(0.1f, (now - lastFrame) / 1e9f)
    lastFrame = now
    var source = 0
    val raw = FloatArray(BANDS)
    var got = false
    if (now - lastFeedAt < 400_000_000L && fromRing(now)) {
      source = 1
      got = true
      toBands(mag, N / 2, feedRate.toDouble() / N, raw, 1f)
    } else {
      val fft = sysFft
      if (fft != null && now - sysAt < 600_000_000L) {
        source = 2
        got = true
        val half = fft.size / 2
        for (k in 1 until half) {
          val r = fft[2 * k].toFloat()
          val i = fft[2 * k + 1].toFloat()
          mag[k] = sqrt(r * r + i * i)
        }
        mag[0] = 0f
        toBands(mag, half, sysRate.toDouble() / fft.size, raw, 1f / 128f)
      }
    }
    // Smooth: fast attack, slower release (frame-rate independent).
    val up = 1f - exp(-dt / 0.035f)
    val down = 1f - exp(-dt / 0.22f)
    var sum = 0f
    for (b in 0 until BANDS) {
      val target = if (got) raw[b] else 0f
      bands[b] += (target - bands[b]) * if (target > bands[b]) up else down
      sum += bands[b]
    }
    val nb = avg(raw, 0, 6)
    val nm = avg(raw, 6, 16)
    val nh = avg(raw, 16, BANDS)
    bass += ((if (got) nb else 0f) - bass) * if (nb > bass) up else down
    mid += ((if (got) nm else 0f) - mid) * if (nm > mid) up else down
    high += ((if (got) nh else 0f) - high) * if (nh > high) up else down
    level += ((sum / BANDS) - level) * 0.25f
    // Kick: a jump in bass well above its running average.
    bassAvg += (nb - bassAvg) * (1f - exp(-dt / 0.45f))
    val flux = nb - prevBass
    prevBass = nb
    if (got && flux > 0.06f && nb > bassAvg * 1.12f + 0.05f) kick = max(kick, min(1f, 0.55f + flux * 2.5f))
    kick *= exp(-dt / 0.16f)
    val out = FloatArray(6 + BANDS)
    out[0] = source.toFloat()
    out[1] = level
    out[2] = bass
    out[3] = mid
    out[4] = high
    out[5] = kick
    for (b in 0 until BANDS) out[6 + b] = bands[b]
    return out
  }

  private fun avg(a: FloatArray, from: Int, to: Int): Float {
    var s = 0f
    for (i in from until to) s += a[i]
    return s / (to - from)
  }

  /** Copies the N mono samples ending at the current playout position into [dst]. */
  private fun ringWindow(now: Long, dst: FloatArray): Boolean {
    synchronized(lock) {
      if (written < N) return false
      val rate = feedRate
      // Where the speaker is now: last reported playout time, moved on by the time since.
      val head = if (playheadUs == Long.MIN_VALUE) endUs else playheadUs + min(250_000L, (now - playheadAt) / 1000)
      val behindUs = (endUs - head).coerceIn(0L, (RING - N).toLong() * 1_000_000L / rate)
      val endIdx = written - behindUs * rate / 1_000_000L
      val startIdx = max(written - RING + 1, endIdx - N)
      if (endIdx - startIdx < N) return false
      for (i in 0 until N) dst[i] = ring[((startIdx + i) and (RING - 1).toLong()).toInt()]
    }
    return true
  }

  private val samples = FloatArray(N)

  /** Copies the N samples ending at the current playout position and transforms them. */
  private fun fromRing(now: Long): Boolean {
    if (!ringWindow(now, samples)) return false
    for (i in 0 until N) {
      re[i] = samples[i] * window[i]
      im[i] = 0f
    }
    fft(re, im)
    for (k in 0 until N / 2) mag[k] = sqrt(re[k] * re[k] + im[k] * im[k]) * (2f / (N * 0.5f))
    return true
  }

  /** Magnitudes → 0–1 band values on a −70…−10 dB scale, with a gentle treble tilt. */
  private fun toBands(m: FloatArray, bins: Int, hzPerBin: Double, out: FloatArray, scale: Float) {
    for (b in 0 until BANDS) {
      val lo = max(1, (edges[b] / hzPerBin).toInt())
      val hi = max(lo + 1, min(bins, (edges[b + 1] / hzPerBin).toInt()))
      var peak = 0f
      for (k in lo until min(hi, bins)) peak = max(peak, m[k] * scale)
      val db = 20.0 * log10(max(1e-7, peak.toDouble())) + 3.0 * ln(1.0 + b) // tilt: treble is naturally quieter
      out[b] = ((db + 70.0) / 60.0).coerceIn(0.0, 1.0).toFloat()
    }
  }

  /** In-place radix-2 FFT. */
  private fun fft(x: FloatArray, y: FloatArray) {
    val n = x.size
    var j = 0
    for (i in 1 until n) {
      var bit = n shr 1
      while (j and bit != 0) {
        j = j xor bit
        bit = bit shr 1
      }
      j = j xor bit
      if (i < j) {
        var t = x[i]; x[i] = x[j]; x[j] = t
        t = y[i]; y[i] = y[j]; y[j] = t
      }
    }
    var len = 2
    while (len <= n) {
      val ang = -2 * PI / len
      val wr = cos(ang).toFloat()
      val wi = sin(ang).toFloat()
      var i = 0
      while (i < n) {
        var cr = 1f
        var ci = 0f
        for (k in 0 until len / 2) {
          val a = i + k
          val b = a + len / 2
          val tr = x[b] * cr - y[b] * ci
          val ti = x[b] * ci + y[b] * cr
          x[b] = x[a] - tr
          y[b] = y[a] - ti
          x[a] += tr
          y[a] += ti
          val ncr = cr * wr - ci * wi
          ci = cr * wi + ci * wr
          cr = ncr
        }
        i += len
      }
      len = len shl 1
    }
  }

  /* ───── ATHS (the Element visualizer): exactly its design's analysis (PORTING.md §5) ───── */
  private val athsBuf = FloatArray(N)
  private val athsRe = DoubleArray(N)
  private val athsIm = DoubleArray(N)

  /**
   * [source (0 none, 1 Aura, 2 phone), RMS level, 32 bands 0–1] from the latest window of what's
   * playing: 2048 samples at the playout position (Aura) or the system mix's waveform capture
   * (phone, 1024 8-bit samples). No sound → all zeros.
   */
  fun aths(): FloatArray {
    val now = SystemClock.elapsedRealtimeNanos()
    val out = FloatArray(2 + Aths.BANDS)
    var n = 0
    var rate = 0.0
    if (now - lastFeedAt < 400_000_000L && ringWindow(now, athsBuf)) {
      n = N
      rate = feedRate.toDouble()
      out[0] = 1f
    } else {
      val w = sysWave
      if (w != null && now - sysAt < 600_000_000L && w.size >= 2 && w.size <= N && (w.size and (w.size - 1)) == 0) {
        n = w.size
        for (i in 0 until n) athsBuf[i] = ((w[i].toInt() and 0xff) - 128) / 128f
        rate = sysRate.toDouble()
        out[0] = 2f
      }
    }
    if (n == 0) return out
    out[1] = Aths.level(athsBuf, n).toFloat()
    val spec = Aths.spectrum(athsBuf, n, rate, athsRe, athsIm)
    for (b in 0 until Aths.BANDS) out[2 + b] = spec[b].toFloat()
    return out
  }
}
