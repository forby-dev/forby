package org.forby.client;

import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

final class Bridge {
    static final String OFFLINE = "Offline";
    static final String CONNECTING = "Connecting";
    static final String ONLINE = "Online";
    static final String DISCONNECTING = "Disconnecting";
    private static Bridge instance;

    final Context context;
    final List<String> profiles = new ArrayList<>();
    private final List<Integer> subscriptions = new ArrayList<>();
    private JSONArray details = new JSONArray();
    List<Long> latencies = Collections.emptyList();
    final File data;
    final Handler main = new Handler(Looper.getMainLooper());
    long revision;
    int selectedRow = -1;
    long connectedSince;
    boolean ready;
    boolean busy;
    boolean pinging;
    String preferredMode = "Tun";
    String network = OFFLINE;
    String server = "";
    String notice = "";
    String startupError;
    Runnable listener;
    JSONObject statistics = new JSONObject();
    Runnable statisticsListener;

    static Bridge get(Context context) {
        if (instance == null) {
            instance = new Bridge(context.getApplicationContext());
        }
        return instance;
    }

    static Bridge running() {
        return instance;
    }

    private Bridge(Context context) {
        this.context = context;
        data = new File(context.getNoBackupFilesDir(), "forby");
        new Thread(this::initialize, "Forby startup").start();
    }

    void retryStartup() {
        if (startupError != null) {
            startupError = null;
            notice = "";
            new Thread(this::initialize, "Forby startup").start();
            changed();
        }
    }

    private void initialize() {
        String failureMessage = "Не удалось подготовить геоданные Xray";
        try {
            File assets = new File(context.getNoBackupFilesDir(), "xray-26.11.9");
            Files.createDirectories(assets.toPath());
            for (String name : new String[]{"geoip.dat", "geosite.dat"}) {
                File destination = new File(assets, name);
                if (!destination.isFile()) {
                    File temporary = new File(assets, name + ".tmp");
                    try (InputStream input = context.getAssets().open(name)) {
                        Files.copy(input, temporary.toPath(), StandardCopyOption.REPLACE_EXISTING);
                    }
                    Files.move(temporary.toPath(), destination.toPath(), StandardCopyOption.ATOMIC_MOVE);
                }
            }
            failureMessage = "Не удалось загрузить модуль Forby";
            System.loadLibrary("forby");
            File xray = new File(context.getApplicationInfo().nativeLibraryDir, "libxray_exec.so");
            if (!xray.canExecute()) {
                postStartupFailure("Исполняемый файл Xray недоступен");
                return;
            }
            failureMessage = "Не удалось запустить сетевой процесс";
            if (!nativeInit(data.getPath(), xray.getPath(), assets.getPath(),
                    Build.VERSION.RELEASE, Build.MODEL)) {
                postStartupFailure(failureMessage);
            }
        } catch (IOException | RuntimeException | LinkageError failure) {
            postStartupFailure(failureMessage);
        }
    }

    private void postStartupFailure(String message) {
        main.post(() -> {
            startupFailed(message);
            changed();
        });
    }

    private void startupFailed(String message) {
        ready = false;
        busy = false;
        pinging = false;
        network = OFFLINE;
        server = "";
        notice = "";
        startupError = message;
        TunnelService.update(network, server);
    }

    boolean send(String command) {
        if (ready && nativeCommand(command)) {
            return true;
        }
        report("Сетевой процесс недоступен");
        return false;
    }

    void chooseMode(int row) {
        String selection = row == 0 ? "Tun" : "Proxy";
        if (ready && !selection.equals(preferredMode)
                && send(fields("SetMode", selection).toString())) {
            preferredMode = selection;
        }
    }

    boolean selectProfile(long revision, int row) {
        if (!ready || busy || (!OFFLINE.equals(network) && !ONLINE.equals(network))
                || this.revision != revision || profileName(row) == null) {
            return false;
        }
        if (!send(fields("Select", fields("revision", revision, "row", row)).toString())) {
            return false;
        }
        selectedRow = row;
        changed();
        return true;
    }

    boolean startConnection(boolean tun, long revision, int row) {
        if (!OFFLINE.equals(network)) {
            return false;
        }
        Intent intent = new Intent(context, TunnelService.class)
            .setAction(TunnelService.CONNECT)
            .putExtra("tun", tun)
            .putExtra("revision", revision)
            .putExtra("row", row);
        network = CONNECTING;
        notice = "";
        try {
            context.startForegroundService(intent);
        } catch (RuntimeException exception) {
            network = OFFLINE;
            notice = "Android не запустил сетевой сервис";
        }
        changed();
        return CONNECTING.equals(network);
    }

    void disconnect() {
        if (ONLINE.equals(network) || CONNECTING.equals(network)) {
            if (send(JSONObject.quote("Disconnect"))) {
                network = DISCONNECTING;
                changed();
            }
        }
    }

    void report(String message) {
        notice = message;
        changed();
    }

    void failedStart(String message) {
        network = OFFLINE;
        server = "";
        report(message);
    }

    private void changed() {
        if (listener != null) {
            listener.run();
        }
        ConnectionTileService.connectionChanged(this);
    }

    // Called by the Rust worker on its own thread.
    @SuppressWarnings("unused")
    private void onEvent(String encoded) {
        main.post(() -> {
            try {
                JSONObject event = new JSONObject(encoded);
                if (event.has("Statistics")) {
                    statistics = event.getJSONObject("Statistics");
                    if (statisticsListener != null) {
                        statisticsListener.run();
                    }
                    return;
                }
                apply(event);
                changed();
            } catch (JSONException exception) {
                report("Не удалось прочитать состояние Forby");
            }
        });
    }

    private void apply(JSONObject event) throws JSONException {
        if (event.has("Profiles")) {
            JSONObject state = event.getJSONObject("Profiles");
            JSONArray rows = state.getJSONArray("rows");
            profiles.clear();
            subscriptions.clear();
            for (int i = 0; i < rows.length(); i++) {
                JSONObject row = rows.getJSONObject(i);
                profiles.add(row.getString("name"));
                subscriptions.add(row.getInt("subscription"));
            }
            selectedRow = profiles.isEmpty() ? -1 : state.optInt("selected", 0);
            details = state.getJSONArray("details");
            latencies = Collections.emptyList();
            revision = state.getLong("revision");
            startupError = null;
            ready = true;
        } else if (event.has("PreferredMode")) {
            preferredMode = event.getString("PreferredMode");
        } else if (event.has("Busy")) {
            busy = event.getBoolean("Busy");
        } else if (event.has("Latency")) {
            pinging = event.isNull("Latency");
            JSONArray results = event.optJSONArray("Latency");
            List<Long> measurements = new ArrayList<>();
            if (results != null) {
                for (int i = 0; i < results.length(); i++) {
                    measurements.add(results.isNull(i) ? null : results.getLong(i));
                }
            }
            latencies = measurements;
            if (pinging || !measurements.isEmpty()) {
                notice = pinging ? "Проверяем задержку…" : "Проверка задержки завершена";
            }
        } else if (event.has("Imported")) {
            int skipped = event.getJSONObject("Imported").getInt("skipped");
            notice = skipped == 0 ? "" : "Пропущено профилей: " + skipped;
        } else if (event.has("Network")) {
            Object state = event.get("Network");
            if (state instanceof JSONObject) {
                JSONObject values = (JSONObject) state;
                if (values.has(ONLINE)) {
                    network = ONLINE;
                    connectedSince = SystemClock.elapsedRealtime();
                    server = values.getJSONObject(ONLINE).getString("server");
                } else {
                    network = CONNECTING;
                }
            } else {
                network = (String) state;
                if (OFFLINE.equals(network)) {
                    server = "";
                }
            }
            TunnelService.update(network, server);
        } else if (event.has("Notice")) {
            JSONObject message = event.getJSONObject("Notice");
            notice = message.getString("message");
            if (message.getBoolean("error") && CONNECTING.equals(network)) {
                network = OFFLINE;
                server = "";
                TunnelService.update(network, server);
            }
        } else if (event.has("Exited")) {
            startupFailed(event.isNull("Exited") ? "Сетевой процесс остановлен" : event.getString("Exited"));
        }
    }

    JSONObject subscription(int row) {
        return row >= 0 && row < subscriptions.size()
            ? details.optJSONObject(subscriptions.get(row)) : null;
    }

    String profileName(int row) {
        return row >= 0 && row < profiles.size() ? profiles.get(row) : null;
    }

    String[] profileLabels() {
        String[] labels = profiles.toArray(new String[0]);
        for (int i = 0; i < labels.length && i < latencies.size(); i++) {
            Long latency = latencies.get(i);
            labels[i] += latency == null ? " · Нет ответа" : " · " + latency + " мс";
        }
        return labels;
    }

    @SuppressWarnings("unused")
    private int openTunnel(String ipv4Dns, String ipv6Dns) throws IOException {
        TunnelService service = TunnelService.current;
        return service == null ? -1 : service.openTunnel(ipv4Dns, ipv6Dns);
    }

    static JSONObject fields(Object... pairs) {
        JSONObject object = new JSONObject();
        try {
            for (int i = 0; i < pairs.length; i += 2) {
                object.put((String) pairs[i], pairs[i + 1]);
            }
        } catch (JSONException exception) {
            throw new IllegalArgumentException(exception);
        }
        return object;
    }

    private native boolean nativeInit(String directory, String xray, String assets,
                                      String osVersion, String deviceModel);
    private native boolean nativeCommand(String command);
}
