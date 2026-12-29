package org.dash.wallet.device

import android.app.Activity
import android.graphics.Color
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.Size
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.CameraState
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.TorchState
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import zxingcpp.BarcodeReader
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.hypot

/**
 * Native live QR scanner backed by CameraX and open-source ZXing-C++ (Apache-2.0, zero Play
 * Services dependencies). Mounts a TextureView-backed `PreviewView` directly behind the
 * transparent `WebView` so `ScanScreen`'s chrome sits over the live camera preview.
 */
class NativeScanner(
  private val activity: Activity,
  private val onCodes: (List<String>) -> Unit,
  private val onLost: () -> Unit,
) {
  private val analyzerExecutor: ExecutorService = Executors.newSingleThreadExecutor()
  private val reader: BarcodeReader by lazy {
    BarcodeReader(
      BarcodeReader.Options(
        formats = setOf(BarcodeReader.Format.QR_CODE),
        tryHarder = true,
        tryRotate = true,
        tryInvert = true,
        tryDownscale = true,
      ),
    )
  }

  private var previewView: PreviewView? = null
  private var cameraProvider: ProcessCameraProvider? = null
  private var camera: Camera? = null
  /** Answers a start still waiting for its camera to open. */
  private var pending: (() -> Unit)? = null
  /** Ends the running scan as lost, with the reason for the log. */
  private var loseCamera: ((String) -> Unit)? = null
  private val main = Handler(Looper.getMainLooper())
  /** Runs when the camera has not been open for too long. */
  private var waiting: Runnable? = null

  /** Bumped on every start and stop so stale async camera callbacks tear down cleanly. */
  @Volatile
  private var generation: Long = 0L

  /** Accessed exclusively on `analyzerExecutor`. */
  private var lastGeneration: Long = -1L
  private var lastTexts: List<String> = emptyList()
  private var lastSentAt: Long = 0L
  private var failures = DecodeFailures()

  fun start(webView: WebView?, invoke: Invoke) {
    activity.runOnUiThread {
      val owner = activity as? LifecycleOwner
      val parent = webView?.parent as? ViewGroup
      if (owner == null || parent == null) {
        invoke.resolve(JSObject().put("kind", "unavailable"))
        return@runOnUiThread
      }
      generation += 1L
      val mine = generation
      teardownUiOnly()

      val future = ProcessCameraProvider.getInstance(activity)
      future.addListener(
        {
          if (generation != mine) {
            invoke.resolve(JSObject().put("kind", "unavailable"))
            return@addListener
          }
          val provider = runCatching { future.get() }.getOrNull()
          if (provider == null) {
            invoke.resolve(JSObject().put("kind", "unavailable"))
            return@addListener
          }
          val selector = pickCamera(provider)
          if (selector == null) {
            invoke.resolve(JSObject().put("kind", "noCamera"))
            return@addListener
          }

          val preview = PreviewView(activity).apply {
            layoutParams = FrameLayout.LayoutParams(
              ViewGroup.LayoutParams.MATCH_PARENT,
              ViewGroup.LayoutParams.MATCH_PARENT,
            )
            // TextureView composites cleanly behind the transparent WebView and Privacy cover.
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
            // Until the camera's first frame.
            setBackgroundColor(Color.BLACK)
          }
          val webIndex = parent.indexOfChild(webView).coerceAtLeast(0)
          parent.addView(preview, webIndex)

          val previewUseCase = Preview.Builder().build().also {
            it.surfaceProvider = preview.surfaceProvider
          }
          val resolutionSelector = ResolutionSelector.Builder()
            .setResolutionStrategy(
              ResolutionStrategy(
                Size(1920, 1080),
                ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
              ),
            )
            .build()
          val analysis = ImageAnalysis.Builder()
            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
            .setResolutionSelector(resolutionSelector)
            .build()
          analysis.setAnalyzer(analyzerExecutor) { image -> analyzeFrame(mine, image) }

          try {
            provider.unbindAll()
            val bound = provider.bindToLifecycle(owner, selector, previewUseCase, analysis)
            cameraProvider = provider
            previewView = preview
            camera = bound
            follow(bound, owner, mine, invoke)
          } catch (e: Exception) {
            Log.w(TAG, "native scanner failed to bind camera", e)
            parent.removeView(preview)
            invoke.resolve(JSObject().put("kind", "unavailable"))
          }
        },
        ContextCompat.getMainExecutor(activity),
      )
    }
  }

  /**
   * Answers `invoke` once the camera has opened or failed to; a camera lost after that is `onLost`.
   * While another app holds the camera, CameraX tries again on its own for half an hour without an
   * error to act on, so a camera that is not open for `OPEN_WAIT_MS` counts as lost too.
   */
  private fun follow(bound: Camera, owner: LifecycleOwner, mine: Long, invoke: Invoke) {
    var answered = false
    pending = { if (!answered) invoke.resolve(JSObject().put("kind", "unavailable")) }
    val lose = { why: String ->
      Log.w(TAG, "native scanner lost its camera: $why")
      generation += 1L
      if (answered) onLost()
      teardownUiOnly()
    }
    loseCamera = lose
    fun waitForOpen() {
      val late = object : Runnable {
        override fun run() {
          if (generation != mine) return
          if (owner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) lose("not open in time") else main.postDelayed(this, OPEN_WAIT_MS)
        }
      }
      waiting = late
      main.postDelayed(late, OPEN_WAIT_MS)
    }
    waitForOpen()
    bound.cameraInfo.cameraState.observe(owner) { state ->
      if (generation != mine) return@observe
      val error = state.error
      // PENDING_OPEN waits for another app to let go of the camera.
      val lost = state.type == CameraState.Type.PENDING_OPEN || error?.type == CameraState.ErrorType.CRITICAL
      when {
        lost -> lose("${state.type} ${error?.code}")
        state.type == CameraState.Type.OPEN -> {
          stopWaiting()
          if (!answered) {
            answered = true
            invoke.resolve(JSObject().put("kind", "live").put("torch", bound.cameraInfo.hasFlashUnit()))
          }
        }
        waiting == null -> waitForOpen()
      }
    }
  }

  private fun stopWaiting() {
    waiting?.let(main::removeCallbacks)
    waiting = null
  }

  fun stop(done: () -> Unit) {
    activity.runOnUiThread {
      generation += 1L
      teardownUiOnly()
      done()
    }
  }

  fun setTorch(on: Boolean, done: (Boolean) -> Unit) {
    activity.runOnUiThread {
      val bound = camera
      if (bound == null || !bound.cameraInfo.hasFlashUnit()) {
        done(false)
        return@runOnUiThread
      }
      val future = bound.cameraControl.enableTorch(on)
      future.addListener(
        {
          val actual = bound.cameraInfo.torchState.value == TorchState.ON
          done(actual)
        },
        ContextCompat.getMainExecutor(activity),
      )
    }
  }

  fun destroy() {
    generation += 1L
    activity.runOnUiThread { teardownUiOnly() }
    analyzerExecutor.shutdown()
  }

  private fun teardownUiOnly() {
    stopWaiting()
    pending?.invoke()
    pending = null
    loseCamera = null
    (activity as? LifecycleOwner)?.let { camera?.cameraInfo?.cameraState?.removeObservers(it) }
    camera?.let { bound ->
      if (bound.cameraInfo.hasFlashUnit()) {
        runCatching { bound.cameraControl.enableTorch(false) }
      }
    }
    camera = null
    runCatching { cameraProvider?.unbindAll() }
    cameraProvider = null
    previewView?.let { view -> (view.parent as? ViewGroup)?.removeView(view) }
    previewView = null
  }

  private fun pickCamera(provider: ProcessCameraProvider): CameraSelector? {
    if (runCatching { provider.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA) }.getOrDefault(false)) {
      return CameraSelector.DEFAULT_BACK_CAMERA
    }
    if (runCatching { provider.hasCamera(CameraSelector.DEFAULT_FRONT_CAMERA) }.getOrDefault(false)) {
      return CameraSelector.DEFAULT_FRONT_CAMERA
    }
    return null
  }

  private fun analyzeFrame(mine: Long, image: ImageProxy) {
    image.use { proxy ->
      if (generation != mine) return
      if (mine != lastGeneration) {
        lastGeneration = mine
        lastTexts = emptyList()
        lastSentAt = 0L
        failures = DecodeFailures()
      }
      val results = runCatching { reader.read(proxy) }.getOrElse { e ->
        if (failures.failed(e)) {
          Log.w(TAG, "native scanner cannot decode", e)
          activity.runOnUiThread { if (generation == mine) loseCamera?.invoke("cannot decode") }
        }
        return
      }
      failures.read()
      if (results.isEmpty()) return
      val seen = LinkedHashSet<String>(results.size)
      // The code nearest the middle of the view first. Positions are in the crop, turned upright.
      val crop = image.cropRect
      val turned = image.imageInfo.rotationDegrees % 180 != 0
      val middleX = (if (turned) crop.height() else crop.width()) / 2.0
      val middleY = (if (turned) crop.width() else crop.height()) / 2.0
      val ordered = results.sortedBy { r ->
        val p = r.position
        hypot((p.topLeft.x + p.bottomRight.x) / 2.0 - middleX, (p.topLeft.y + p.bottomRight.y) / 2.0 - middleY)
      }
      for (r in ordered) {
        // One part of a message split over several codes: a payment link would lose its end.
        if (r.sequenceSize > 0) continue
        val text = r.text
        if (!text.isNullOrBlank()) seen.add(text)
      }
      if (seen.isEmpty()) return
      val texts = seen.toList()
      val now = SystemClock.elapsedRealtime()
      if (texts == lastTexts && now - lastSentAt < DEDUPE_MS) return
      lastTexts = texts
      lastSentAt = now
      activity.runOnUiThread {
        if (generation == mine && camera != null) {
          onCodes(texts)
        }
      }
    }
  }

  private companion object {
    const val TAG = "dw-scanner"
    const val DEDUPE_MS = 400L
    const val OPEN_WAIT_MS = 8000L
  }
}
