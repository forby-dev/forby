package org.forby.client;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.VpnService;
import android.os.ParcelFileDescriptor;

import java.io.IOException;

public final class TunnelService extends VpnService {
    static final String CONNECT = "org.forby.client.CONNECT";
    private static final String DISCONNECT = "org.forby.client.DISCONNECT";
    private static final String CHANNEL = "connection";
    private static final int NOTIFICATION = 1;
    static volatile TunnelService current;
    private volatile boolean acceptsTunnel;

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        Bridge bridge = Bridge.get(this);
        if (intent == null) {
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        if (DISCONNECT.equals(intent.getAction())) {
            bridge.disconnect();
        } else if (CONNECT.equals(intent.getAction()) && current == null) {
            boolean tun = intent.getBooleanExtra("tun", true);
            try {
                getSystemService(NotificationManager.class).createNotificationChannel(
                    new NotificationChannel(CHANNEL, "Подключение", NotificationManager.IMPORTANCE_LOW));
                startForeground(NOTIFICATION, notification("Подключаем…", ""));
            } catch (RuntimeException exception) {
                bridge.failedStart("Android не запустил сетевой сервис");
                stopSelf(startId);
                return START_NOT_STICKY;
            }
            acceptsTunnel = tun;
            current = this;
            String command = Bridge.fields("Connect", Bridge.fields(
                "mode", tun ? "Tun" : "Proxy",
                "revision", intent.getLongExtra("revision", 0),
                "row", intent.getIntExtra("row", -1)
            )).toString();
            if (!bridge.send(command)) {
                finishConnection();
                bridge.failedStart("Не удалось запустить Xray");
            }
        }
        return START_NOT_STICKY;
    }

    int openTunnel(String ipv4Dns, String ipv6Dns) throws IOException {
        if (!acceptsTunnel) {
            return -1;
        }
        Builder builder = new Builder()
            .setSession("Network")
            .setMtu(1500)
            .addAddress("10.255.253.1", 30)
            .addAddress("fdfe:dcba:9876::1", 126)
            .addRoute("0.0.0.0", 0)
            .addRoute("::", 0)
            .addDnsServer(ipv4Dns)
            .addDnsServer(ipv6Dns)
            .setConfigureIntent(openApp());
        try {
            // Xray is a child process with Forby's UID. Its sockets use the underlying network.
            builder.addDisallowedApplication(getPackageName());
        } catch (PackageManager.NameNotFoundException exception) {
            throw new IOException(exception);
        }
        try (ParcelFileDescriptor tunnel = builder.establish()) {
            return tunnel == null || !acceptsTunnel ? -1 : tunnel.detachFd();
        }
    }

    static void update(String state, String server) {
        TunnelService service = current;
        if (service != null && Bridge.OFFLINE.equals(state)) {
            service.finishConnection();
        } else if (service != null && Bridge.ONLINE.equals(state)) {
            service.getSystemService(NotificationManager.class).notify(
                NOTIFICATION, service.notification("Подключено", server));
        } else if (service != null && Bridge.CONNECTING.equals(state)) {
            service.getSystemService(NotificationManager.class).notify(
                NOTIFICATION, service.notification("Подключаем…", ""));
        }
    }

    @Override public void onRevoke() {
        acceptsTunnel = false;
        new android.os.Handler(getMainLooper()).post(() -> Bridge.get(this).disconnect());
    }

    @Override public void onDestroy() {
        if (current == this) {
            current = null;
            acceptsTunnel = false;
            Bridge.get(this).disconnect();
        }
        super.onDestroy();
    }

    private void finishConnection() {
        acceptsTunnel = false;
        current = null;
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    private Notification notification(String title, String server) {
        Intent disconnect = new Intent(this, TunnelService.class).setAction(DISCONNECT);
        PendingIntent stop = PendingIntent.getService(this, 1, disconnect, PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.status_icon)
            .setContentTitle(title)
            .setContentText(server)
            .setContentIntent(openApp())
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .addAction(new Notification.Action.Builder(null, "Отключить", stop).build())
            .build();
    }

    private PendingIntent openApp() {
        Intent intent = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE);
    }
}
