package cc.hafa.scenic

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import cc.hafa.scenic.core.Movement

/**
 * Debug builds: hands [WalkRecorder] a movement the phone did not sense, for the emulator, as in
 * `adb shell am broadcast -n cc.hafa.scenic/.FakeWalkTransitionReceiver --es movement walking`
 * (or `still`, `vehicle`, `bicycle`, `running`).
 */
class FakeWalkTransitionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val name = intent.getStringExtra("movement")?.uppercase() ?: return
        val movement = Movement.entries.firstOrNull { it.name == name } ?: return
        (context.applicationContext as ScenicApplication).walkRecorder.moved(movement, SystemClock.elapsedRealtime())
    }
}
