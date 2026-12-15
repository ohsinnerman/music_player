// Desktop JVM test for Aths.kt against the Python original's numbers (no Android needed):
//   kotlinc ../android/src/main/java/expo/modules/auraaudioroute/Aths.kt AthsTest.kt -include-runtime -d /tmp/aths.jar && java -jar /tmp/aths.jar aths/aths.json

import expo.modules.auraaudioroute.Aths
import java.io.File
import kotlin.math.*

fun main(args: Array<String>) {
  val json = File(args.getOrElse(0) { "aths/aths.json" }).readText()
  val audio = json.substring(json.indexOf("\"audio\""))
  val sr = Regex("\"rate\": (\\d+)").find(audio)!!.groupValues[1].toInt()
  val frames = Regex("\\{\"t\": ([^,]+), \"level\": ([^,]+), \"spec\": \\[([^\\]]*)\\]").findAll(audio).toList()
  fun signal(n0: Long, n: Int) = FloatArray(n) { i ->
    val t = (n0 + i) / sr.toDouble()
    val ph = ((t % 0.5) + 0.5) % 0.5
    val kick = sin(2 * PI * (50 + 60 * exp(-ph * 30)) * ph) * exp(-ph * 9)
    val bass = 0.25 * sin(2 * PI * 82.4 * t)
    val hats = 0.08 * sin(2 * PI * 9000 * t) * (if (sin(2 * PI * 8 * t) > 0.6) 1.0 else 0.0)
    (0.6 * kick + bass + hats).toFloat()
  }
  val re = DoubleArray(2048)
  val im = DoubleArray(2048)
  var worst = 0.0
  for (m in frames) {
    val t = m.groupValues[1].toDouble()
    val end = Math.round(t * sr)
    val s = if (end >= 2048) signal(end - 2048, 2048) else FloatArray(2048 - end.toInt()) + signal(0, end.toInt())
    val spec = Aths.spectrum(s, 2048, sr.toDouble(), re, im)
    val want = m.groupValues[3].split(",").map { it.trim().toDouble() }
    for (b in 0 until 32) worst = max(worst, abs(spec[b] - want[b]))
    worst = max(worst, abs(Aths.level(s, 2048) - m.groupValues[2].toDouble()))
  }
  println("${frames.size} frames, worst difference $worst")
  if (frames.size < 100 || worst > 1e-6) kotlin.system.exitProcess(1)
}
