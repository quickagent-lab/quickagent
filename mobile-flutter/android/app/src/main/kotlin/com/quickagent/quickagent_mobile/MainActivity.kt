package com.quickagent.quickagent_mobile

import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var quickBoxBridge: QuickBoxBridge? = null
    private var emuAudioBridge: EmuAudioBridge? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val bridge = QuickBoxBridge(applicationContext)
        quickBoxBridge = bridge
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            "com.quickagent.mobile/quickbox"
        ).setMethodCallHandler(bridge)

        val audioBridge = EmuAudioBridge()
        emuAudioBridge = audioBridge
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            "com.quickagent.mobile/emu_audio"
        ).setMethodCallHandler(audioBridge)
    }

    override fun onDestroy() {
        emuAudioBridge?.stopAudio()
        quickBoxBridge?.stopTunnel()
        super.onDestroy()
    }
}
