package dev.rusticstack.vanish;

import android.app.Activity;
import android.app.Application;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.drawable.Icon;
import android.net.ConnectivityManager;
import android.net.IpPrefix;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.RouteInfo;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;

import java.io.File;
import java.util.HashSet;
import java.util.Set;

/**
 * Keeps the process, and so the Rust client's connection, while no screen is shown. Here is
 * only what Android hands to Java classes alone: the service, its notifications, the network
 * and screen callbacks and the start of the phone. Everything else is in
 * ext/vanish-native/src/android.rs.
 */
public final class KeepAliveService extends Service implements Application.ActivityLifecycleCallbacks {
    static {
        System.loadLibrary("nsh");
    }

    private static volatile boolean running;

    /** Starts the client if there is none, and words the notification. */
    private static native boolean nativeStart(Context app, boolean network);

    private static native void nativeStop();

    static boolean allowed(Context context) {
        return context.getSystemService(NotificationManager.class).areNotificationsEnabled();
    }

    /** Only the VPN that carries this app's traffic. A Wi-Fi or mobile route is never a hint. */
    static String vpnRoutes(Context context) {
        ConnectivityManager manager = context.getSystemService(ConnectivityManager.class);
        Network active = manager.getActiveNetwork();
        if (active == null) return "";
        NetworkCapabilities caps = manager.getNetworkCapabilities(active);
        if (caps == null || !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return "";
        LinkProperties links = manager.getLinkProperties(active);
        if (links == null) return "";
        StringBuilder routes = new StringBuilder();
        for (LinkAddress address : links.getLinkAddresses()) {
            routes.append("local ").append(address.getAddress().getHostAddress())
                    .append('/').append(address.getPrefixLength()).append('\n');
        }
        for (RouteInfo route : links.getRoutes()) {
            IpPrefix destination = route.getDestination();
            routes.append("route ").append(destination.getAddress().getHostAddress())
                    .append('/').append(destination.getPrefixLength()).append('\n');
        }
        return routes.toString();
    }

    /** Whether a network that is not a tunnel is there; Tailscale coming or going calls it too. */
    private static native void nativeNetwork(boolean network);

    private static native void nativeVisible(boolean visible);

    private static native void nativeScreenOn();

    private final Set<Network> networks = new HashSet<>();
    private final Set<Network> vpns = new HashSet<>();
    /** Until a network that is not a tunnel was seen, what Android said at the start holds. */
    private boolean reported;
    private boolean assumed;
    private final Set<Activity> screens = new HashSet<>();
    private ConnectivityManager connectivity;

    private final ConnectivityManager.NetworkCallback watcher = new ConnectivityManager.NetworkCallback() {
        @Override
        public void onAvailable(Network network) {
            ConnectivityManager manager = connectivity != null
                    ? connectivity
                    : getSystemService(ConnectivityManager.class);
            NetworkCapabilities has = manager.getNetworkCapabilities(network);
            if (has == null) {
                report();
            } else if (has.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                if (vpns.add(network)) {
                    report();
                }
            } else {
                boolean changed = networks.add(network) || !reported;
                reported = true;
                if (changed) {
                    report();
                }
            }
        }

        @Override
        public void onLost(Network network) {
            boolean changed = networks.remove(network) | vpns.remove(network);
            if (changed || !reported) {
                report();
            }
        }
    };

    private void report() {
        nativeNetwork(reported ? !networks.isEmpty() : assumed);
    }

    private final BroadcastReceiver changes = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (!allowed(context)) {
                nativeStop();
                stopSelf();
            } else if (Intent.ACTION_SCREEN_ON.equals(intent.getAction())) {
                nativeScreenOn();
            }
        }
    };

    private boolean watching;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        Notification shown = ongoing(this, "Not connected yet");
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, shown, ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING);
        } else {
            startForeground(1, shown);
        }
        running = true;
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        connectivity = manager;
        assumed = manager.getActiveNetwork() != null;
        // Only Rust words the notification from here on, so that an older state never overwrites a newer one.
        if (!allowed(this) || !nativeStart(getApplicationContext(), assumed)) {
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        if (!watching) {
            watching = true;
            // Tunnels too: Tailscale coming or going is what matters most.
            NetworkRequest all = new NetworkRequest.Builder().removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN).build();
            manager.registerNetworkCallback(all, watcher);
            IntentFilter events = new IntentFilter(Intent.ACTION_SCREEN_ON);
            if (Build.VERSION.SDK_INT >= 28) {
                events.addAction(NotificationManager.ACTION_APP_BLOCK_STATE_CHANGED);
            }
            registerReceiver(changes, events);
            getApplication().registerActivityLifecycleCallbacks(this);
        }
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        running = false;
        nativeStop();
        if (watching) {
            ConnectivityManager manager = connectivity != null
                    ? connectivity
                    : getSystemService(ConnectivityManager.class);
            manager.unregisterNetworkCallback(watcher);
            unregisterReceiver(changes);
            getApplication().unregisterActivityLifecycleCallbacks(this);
            watching = false;
        }
        networks.clear();
        vpns.clear();
        screens.clear();
        reported = false;
        connectivity = null;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onActivityStarted(Activity activity) {
        boolean wasEmpty = screens.isEmpty();
        screens.add(activity);
        if (wasEmpty) {
            nativeVisible(true);
        }
    }

    @Override
    public void onActivityStopped(Activity activity) {
        if (screens.remove(activity) && screens.isEmpty()) {
            nativeVisible(false);
        }
    }

    @Override
    public void onActivityCreated(Activity activity, Bundle state) {
    }

    @Override
    public void onActivityResumed(Activity activity) {
    }

    @Override
    public void onActivityPaused(Activity activity) {
    }

    @Override
    public void onActivitySaveInstanceState(Activity activity, Bundle state) {
    }

    @Override
    public void onActivityDestroyed(Activity activity) {
    }

    static void update(Context context, String text) {
        if (running) {
            context.getSystemService(NotificationManager.class).notify(1, ongoing(context, text));
        }
    }

    static void notice(Context context, String tag, String title, String text, String link, boolean sound) {
        Notification shown = (sound
                ? builder(context, "agent", "Agents", NotificationManager.IMPORTANCE_DEFAULT)
                : builder(context, "agent-silent", "Agents, without sound", NotificationManager.IMPORTANCE_LOW))
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .setContentIntent(open(context, tag.hashCode(), link))
                .setAutoCancel(true)
                // A group of its own: Android bundles the rest, and a tap on the bundle does not say which.
                .setGroup(tag)
                .build();
        context.getSystemService(NotificationManager.class).notify(tag, 2, shown);
    }

    static void cancel(Context context, String tag) {
        context.getSystemService(NotificationManager.class).cancel(tag, 2);
    }

    private static final Set<String> createdChannels = new HashSet<>();
    private static PendingIntent homeIntent;

    private static Notification ongoing(Context context, String text) {
        Notification.Builder kept = builder(context, "connection", "Connection", NotificationManager.IMPORTANCE_LOW)
                .setContentTitle(text)
                .setContentIntent(home(context))
                .setOnlyAlertOnce(true)
                .setGroup("connection");
        if (Build.VERSION.SDK_INT >= 31) {
            // Held back for ten seconds by default, and then posted over whatever was said meanwhile.
            kept.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        }
        return kept.build();
    }

    private static Notification.Builder builder(Context context, String channel, String name, int importance) {
        synchronized (createdChannels) {
            if (createdChannels.add(channel)) {
                context.getSystemService(NotificationManager.class)
                        .createNotificationChannel(new NotificationChannel(channel, name, importance));
            }
        }
        return new Notification.Builder(context, channel).setSmallIcon(mark()).setColor(0xffea6f47);
    }

    private static synchronized PendingIntent home(Context context) {
        if (homeIntent == null) {
            homeIntent = open(context.getApplicationContext(), 0, "vanish://home");
        }
        return homeIntent;
    }

    private static Icon mark;

    /** The mark of the app, drawn here: a jar has no pictures. Android takes only its shape. */
    private static synchronized Icon mark() {
        if (mark == null) {
            Bitmap bitmap = Bitmap.createBitmap(96, 96, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(bitmap);
            canvas.translate(12, 4);
            canvas.scale(2.75f, 2.75f);
            Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
            paint.setColor(0xffffffff);
            canvas.drawCircle(22.03f, 10.03f, 2.7f, paint);
            canvas.drawCircle(24.68f, 3.77f, 1.7f, paint);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(6);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeJoin(Paint.Join.ROUND);
            Path v = new Path();
            v.moveTo(3, 3);
            v.lineTo(14, 29);
            v.lineTo(18.87f, 17.49f);
            canvas.drawPath(v, paint);
            mark = Icon.createWithBitmap(bitmap);
        }
        return mark;
    }

    private static PendingIntent open(Context context, int request, String link) {
        Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(link))
                .setClassName(context, "com.longbridge.nsh.AppActivity")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    /** After a restart of the phone or an update of the app, if the connection was kept. */
    public static final class Boot extends BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            File kept = new File(context.getFilesDir(), "background");
            if (new File(kept, "background").exists() && allowed(context)) {
                context.startForegroundService(new Intent(context, KeepAliveService.class));
            }
        }
    }
}
