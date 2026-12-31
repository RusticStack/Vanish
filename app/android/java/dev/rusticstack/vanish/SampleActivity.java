package dev.rusticstack.vanish;

import android.app.Activity;
import android.os.Bundle;
import com.longbridge.nsh.NshView;
import java.io.File;

/** A second copy of the bundled phone UI. Its process has no live client or notification service. */
public final class SampleActivity extends Activity {
    private NshView view;

    static {
        System.loadLibrary("nsh");
    }

    private static native void nativeEnter();

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        nativeEnter();
        view = new NshView(this);
        view.setStorageDirectory(new File(getCacheDir(), "sample-workspace"));
        setContentView(view);
        if (!view.loadAssetBundle("nsh")) finish();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (!view.handleBack()) super.onBackPressed();
    }

    @Override
    protected void onDestroy() {
        view.destroy();
        super.onDestroy();
    }
}
