package io.github.southorange.anyconnect.e2e;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;

public final class MainActivity extends Activity {
    private static final String TAG = "anyconnect-rs-e2e";

    private native int runAnyconnectE2e();

    @Override
    public void onCreate(Bundle state) {
        super.onCreate(state);
        System.loadLibrary("anyconnect_mobile_e2e_runner");
        new Thread(() -> {
            int result = runAnyconnectE2e();
            String text = result == 0 ? "PASS\n" : "FAIL: native runner returned " + result + "\n";
            try (FileOutputStream output = new FileOutputStream(
                    new File(getFilesDir(), "anyconnect-rs-e2e.txt"))) {
                output.write(text.getBytes(StandardCharsets.UTF_8));
            } catch (Exception error) {
                Log.e(TAG, "could not write result", error);
            }
            Log.i(TAG, "ANYCONNECT_RS_E2E_RESULT=" + text.trim());
        }, "anyconnect-rs-e2e").start();
    }
}
