package expo.modules.auraaudioroute

import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * The ATHS design's sound analysis (PORTING.md §5.2–5.3), in doubles like the Python original:
 * RMS level, and 32 log-spaced bands from 40 Hz to 16 kHz — symmetric Hann window, |rfft| / (n/4),
 * the PEAK bin in each band, −60 dB → 0 … 0 dBFS → 1.
 */
object Aths {
  const val BANDS = 32

  fun level(s: FloatArray, n: Int): Double {
    if (n == 0) return 0.0
    var sum = 0.0
    for (i in 0 until n) sum += s[i].toDouble() * s[i].toDouble()
    return sqrt(sum / n)
  }

  /** [re] and [im] are scratch arrays of at least [n]; [n] is a power of two. */
  fun spectrum(s: FloatArray, n: Int, sr: Double, re: DoubleArray, im: DoubleArray): DoubleArray {
    val out = DoubleArray(BANDS)
    if (n < 2) return out
    for (i in 0 until n) {
      re[i] = s[i].toDouble() * (0.5 - 0.5 * cos(2 * PI * i / (n - 1)))
      im[i] = 0.0
    }
    fft(re, im, n)
    val bins = n / 2 + 1
    val mag = DoubleArray(bins) { sqrt(re[it] * re[it] + im[it] * im[it]) / (n * 0.25) }
    val v = 1.0 / (n * (1.0 / sr)) // numpy.fft.rfftfreq
    // numpy.geomspace(40, min(16000, sr / 2), 33)
    val start = 40.0
    val stop = min(16000.0, sr / 2)
    val ls = log10(start)
    val step = (log10(stop) - ls) / BANDS
    val idx = IntArray(BANDS + 1) { i ->
      val e = when (i) {
        0 -> start
        BANDS -> stop
        else -> 10.0.pow(i * step + ls)
      }
      var k = 0
      while (k < bins && k * v < e) k++
      min(k, bins - 1)
    }
    for (b in 0 until BANDS) {
      val lo = idx[b]
      val hi = max(idx[b + 1], lo + 1)
      var raw = Double.NEGATIVE_INFINITY
      for (k in lo until hi) raw = max(raw, mag[k])
      val db = 20 * log10(raw + 1e-12)
      out[b] = ((db + 60.0) / 60.0).coerceIn(0.0, 1.0)
    }
    return out
  }

  /** In-place radix-2 FFT of the first [n] values. */
  private fun fft(x: DoubleArray, y: DoubleArray, n: Int) {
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
      val half = len / 2
      var i = 0
      while (i < n) {
        for (k in 0 until half) {
          val wr = cos(ang * k)
          val wi = sin(ang * k)
          val a = i + k
          val b = a + half
          val tr = x[b] * wr - y[b] * wi
          val ti = x[b] * wi + y[b] * wr
          x[b] = x[a] - tr
          y[b] = y[a] - ti
          x[a] += tr
          y[a] += ti
        }
        i += len
      }
      len = len shl 1
    }
  }
}
