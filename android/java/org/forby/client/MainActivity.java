package org.forby.client;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.StatusBarManager;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.net.VpnService;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.Menu;
import android.view.View;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

public final class MainActivity extends Activity {
    private static final int VPN_PERMISSION = 1;
    private static final int NOTIFICATION_PERMISSION = 2;
    private static final int MATCH = LinearLayout.LayoutParams.MATCH_PARENT;
    private static final int WRAP = LinearLayout.LayoutParams.WRAP_CONTENT;

    private final Runnable render = this::render;
    private final Runnable renderStatistics = this::renderStatistics;
    private AlertDialog statisticsDialog;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            renderTimer();
            bridge.main.postDelayed(this, 1000);
        }
    };
    private Bridge bridge;
    private TextView status;
    private TextView timer;
    private TextView notice;
    private ListView profiles;
    private ArrayAdapter<String> profileAdapter;
    private Spinner mode;
    private Button paste;
    private Button connect;
    private Button ping;
    private long shownRevision;
    private List<Long> shownLatencies;
    private int shownRow = ListView.INVALID_POSITION;
    private boolean permissionPending;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        bridge = Bridge.get(this);
        if (state != null) {
            permissionPending = state.getBoolean("permission");
        }
        buildScreen();
        render();
    }

    @Override protected void onStart() {
        super.onStart();
        bridge.listener = render;
        bridge.statisticsListener = renderStatistics;
        renderStatistics();
        render();
    }

    @Override protected void onStop() {
        bridge.main.removeCallbacks(tick);
        if (bridge.listener == render) {
            bridge.listener = null;
            bridge.statisticsListener = null;
        }
        super.onStop();
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean("permission", permissionPending);
    }

    private void buildScreen() {
        FrameLayout root = new FrameLayout(this);
        root.setFitsSystemWindows(true);
        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setPadding(size(R.dimen.space_xl), size(R.dimen.space_md), size(R.dimen.space_xl), size(R.dimen.space_md));
        root.addView(content, new FrameLayout.LayoutParams(MATCH, MATCH));

        status = new TextView(this);
        status.setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, size(R.dimen.status_size));
        status.setPadding(0, size(R.dimen.space_md), 0, size(R.dimen.space_md));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        add(content, status);
        timer = new TextView(this);
        timer.setTextColor(getColor(R.color.muted_text));
        add(content, timer);

        LinearLayout tools = new LinearLayout(this);
        paste = button("Из буфера");
        paste.setContentDescription("Добавить подписку из буфера обмена");
        paste.setOnClickListener(view -> importClipboard());
        ping = button("Проверить пинг");
        ping.setOnClickListener(view -> bridge.send(JSONObject.quote("Ping")));
        tools.addView(paste, new LinearLayout.LayoutParams(0, WRAP, 1));
        tools.addView(ping, new LinearLayout.LayoutParams(0, WRAP, 1));
        add(content, tools);

        profiles = new ListView(this);
        profiles.setChoiceMode(ListView.CHOICE_MODE_SINGLE);
        profiles.setContentDescription("Серверы");
        profileAdapter = new ArrayAdapter<>(this, android.R.layout.simple_list_item_single_choice);
        profiles.setAdapter(profileAdapter);
        profiles.setOnItemClickListener((parent, view, row, id) -> {
            if (permissionPending || !bridge.selectProfile(shownRevision, row)) {
                if (bridge.selectedRow >= 0) {
                    profiles.setItemChecked(bridge.selectedRow, true);
                } else {
                    profiles.setItemChecked(row, false);
                }
            }
        });
        content.addView(profiles, new LinearLayout.LayoutParams(MATCH, 0, 1));
        TextView empty = new TextView(this);
        empty.setPadding(0, size(R.dimen.space_xl), 0, 0);
        empty.setText("Скопируйте ссылку на подписку и нажмите «Из буфера».");
        content.addView(empty, new LinearLayout.LayoutParams(MATCH, 0, 1));
        profiles.setEmptyView(empty);

        mode = new Spinner(this, Spinner.MODE_DROPDOWN);
        mode.setContentDescription("Режим");
        mode.setAdapter(adapter("TUN", "Прокси"));
        mode.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override public void onItemSelected(AdapterView<?> parent, View view, int row, long id) {
                bridge.chooseMode(row);
            }

            @Override public void onNothingSelected(AdapterView<?> parent) {}
        });
        LinearLayout modes = new LinearLayout(this);
        modes.setGravity(android.view.Gravity.CENTER_VERTICAL);
        TextView label = new TextView(this);
        label.setText("Режим");
        modes.addView(label, new LinearLayout.LayoutParams(0, WRAP, 1));
        modes.addView(mode, new LinearLayout.LayoutParams(0, size(R.dimen.touch_target), 2));
        add(content, modes);

        connect = button("Подключить");
        connect.setOnClickListener(view -> toggle());
        add(content, connect);

        notice = new TextView(this);
        notice.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        add(content, notice);
        setContentView(root);
    }

    private void render() {
        int preferredMode = "Tun".equals(bridge.preferredMode) ? 0 : 1;
        if (mode.getSelectedItemPosition() != preferredMode) {
            mode.setSelection(preferredMode);
        }
        renderProfiles();
        boolean hasProfiles = !bridge.profiles.isEmpty();
        boolean offline = Bridge.OFFLINE.equals(bridge.network);
        boolean online = Bridge.ONLINE.equals(bridge.network);
        boolean startupFailed = bridge.startupError != null;
        String label = "Отключено";
        String action = "Подключить";
        if (startupFailed) {
            label = "Ошибка запуска";
            action = "Повторить запуск";
        } else if (!bridge.ready) {
            label = "Запускаем…";
        } else if (online) {
            label = "Подключено";
            action = "Отключить";
        } else if (Bridge.CONNECTING.equals(bridge.network) || permissionPending) {
            label = "Подключаем…";
        } else if (Bridge.DISCONNECTING.equals(bridge.network)) {
            label = "Отключаем…";
        }
        status.setText(online ? label + " · " + bridge.server : label);
        status.setTextColor(getColor(startupFailed ? R.color.error : online ? R.color.online : offline && !permissionPending && bridge.ready ? R.color.text : R.color.pending));
        renderTimer();
        bridge.main.removeCallbacks(tick);
        if (online && bridge.listener == render) {
            bridge.main.post(tick);
        }
        mode.setEnabled(bridge.ready && offline && !permissionPending);
        connect.setText(action);
        connect.setEnabled(startupFailed || online
            || (bridge.ready && hasProfiles && offline && !bridge.busy && !permissionPending));
        boolean canEdit = bridge.ready && !bridge.busy && !bridge.pinging && !permissionPending;
        paste.setEnabled(canEdit);
        ping.setEnabled(canEdit && hasProfiles);
        String message = startupFailed ? bridge.startupError : bridge.notice;
        if (message.isEmpty() && bridge.busy) {
            message = "Загрузка подписки…";
        }
        notice.setText(message);
        notice.setVisibility(message.isEmpty() ? View.GONE : View.VISIBLE);
        invalidateOptionsMenu();
    }

    private void renderProfiles() {
        boolean profilesChanged = shownRevision != bridge.revision;
        if (profilesChanged || shownLatencies != bridge.latencies) {
            shownRevision = bridge.revision;
            shownLatencies = bridge.latencies;
            profileAdapter.setNotifyOnChange(false);
            profileAdapter.clear();
            profileAdapter.addAll(bridge.profileLabels());
            profileAdapter.notifyDataSetChanged();
        }
        if (profilesChanged || shownRow != bridge.selectedRow) {
            int previousRow = shownRow;
            shownRow = bridge.selectedRow;
            profiles.clearChoices();
            if (shownRow != ListView.INVALID_POSITION) {
                profiles.setItemChecked(shownRow, true);
                if (profilesChanged && shownRow != previousRow) {
                    profiles.setSelection(shownRow);
                }
            }
        }
    }

    private void renderTimer() {
        boolean online = Bridge.ONLINE.equals(bridge.network);
        timer.setVisibility(online ? View.VISIBLE : View.GONE);
        if (!online) {
            return;
        }
        long seconds = (SystemClock.elapsedRealtime() - bridge.connectedSince) / 1000;
        String label = String.format(Locale.ROOT, "В сети %02d:%02d:%02d",
            seconds / 3600, seconds / 60 % 60, seconds % 60);
        if (!label.contentEquals(timer.getText())) {
            timer.setText(label);
        }
    }

    private void importClipboard() {
        ClipData clip = getSystemService(ClipboardManager.class).getPrimaryClip();
        CharSequence value = clip != null && clip.getItemCount() > 0 ? clip.getItemAt(0).getText() : null;
        if (value == null || value.toString().trim().isEmpty()) {
            bridge.report("Скопируйте HTTPS-ссылку на подписку");
        } else {
            bridge.notice = "";
            bridge.send(Bridge.fields("Import", value.toString()).toString());
        }
    }

    private void toggle() {
        if (bridge.startupError != null) {
            bridge.retryStartup();
            return;
        }
        if (Bridge.ONLINE.equals(bridge.network)) {
            bridge.disconnect();
            return;
        }
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                && !getPreferences(MODE_PRIVATE).getBoolean("asked_notifications", false)) {
            getPreferences(MODE_PRIVATE).edit().putBoolean("asked_notifications", true).apply();
            permissionPending = true;
            render();
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, NOTIFICATION_PERMISSION);
        } else {
            prepareConnection();
        }
    }

    private void prepareConnection() {
        if (mode.getSelectedItemPosition() == 0) {
            Intent permission = VpnService.prepare(this);
            if (permission != null) {
                permissionPending = true;
                render();
                startActivityForResult(permission, VPN_PERMISSION);
                return;
            }
        }
        startConnection();
    }

    private void startConnection() {
        permissionPending = false;
        if (bridge.selectedRow != ListView.INVALID_POSITION) {
            bridge.startConnection(mode.getSelectedItemPosition() == 0, shownRevision, bridge.selectedRow);
        }
        render();
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (code == NOTIFICATION_PERMISSION) {
            prepareConnection();
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == VPN_PERMISSION) {
            if (result == RESULT_OK) {
                startConnection();
            } else {
                permissionPending = false;
                bridge.report("Android не разрешил VPN-подключение");
            }
        }
    }

    @Override public boolean onPrepareOptionsMenu(Menu menu) {
        menu.clear();
        boolean canEdit = bridge.ready && !bridge.busy && !bridge.pinging && !bridge.profiles.isEmpty();
        JSONObject details = bridge.subscription(bridge.selectedRow);
        if (details != null && (!details.isNull("title") || !details.isNull("announcement")
                || !details.isNull("web_page") || !details.isNull("support") || !details.isNull("update_hours")
                || !details.isNull("user_info"))) {
            menu.add("О подписке").setOnMenuItemClickListener(item -> {
                showDetails(details);
                return true;
            });
        }
        menu.add("Обновить").setEnabled(canEdit).setOnMenuItemClickListener(item -> {
            bridge.send(JSONObject.quote("Refresh"));
            return true;
        });
        menu.add("Удалить подписку").setEnabled(canEdit).setOnMenuItemClickListener(item -> {
            int row = bridge.selectedRow;
            long revision = shownRevision;
            new AlertDialog.Builder(this).setMessage("Удалить подписку и её профили из Forby?")
                .setNegativeButton("Отмена", null)
                .setPositiveButton("Удалить", (dialog, button) ->
                    bridge.send(Bridge.fields("Remove", Bridge.fields("revision", revision, "row", row)).toString()))
                .show();
            return true;
        });
        menu.add("Статистика").setEnabled(bridge.ready).setOnMenuItemClickListener(item -> {
            showStatistics();
            return true;
        });
        menu.add("Журнал").setOnMenuItemClickListener(item -> {
            openJournal();
            return true;
        });
        if (Build.VERSION.SDK_INT >= 33) {
            menu.add("Добавить плитку Forby").setOnMenuItemClickListener(item -> {
                getSystemService(StatusBarManager.class).requestAddTileService(
                    new ComponentName(this, ConnectionTileService.class), "Forby",
                    Icon.createWithResource(this, R.drawable.status_icon), getMainExecutor(), result -> {
                        if (result != StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED
                                && result != StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED
                                && result != StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_NOT_ADDED) {
                            Toast.makeText(this, "Плитку Forby можно добавить при редактировании шторки",
                                Toast.LENGTH_LONG).show();
                        }
                    });
                return true;
            });
        }
        menu.add("Выход").setOnMenuItemClickListener(item -> {
            bridge.disconnect();
            finishAndRemoveTask();
            return true;
        });
        return true;
    }

    private void showStatistics() {
        statisticsDialog = new AlertDialog.Builder(this).setTitle("Статистика")
            .setMessage("").setNeutralButton("Сбросить", null)
            .setPositiveButton("Закрыть", null)
            .setOnDismissListener(dialog -> statisticsDialog = null)
            .show();
        statisticsDialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(view ->
            new AlertDialog.Builder(this).setMessage("Сбросить статистику запросов?")
                .setNegativeButton("Отмена", null)
                .setPositiveButton("Сбросить", (dialog, button) ->
                    bridge.send(JSONObject.quote("ResetStatistics")))
                .show());
        renderStatistics();
    }

    private void renderStatistics() {
        if (statisticsDialog == null) {
            return;
        }
        JSONObject counts = bridge.statistics.optJSONObject("counts");
        long proxied = counts == null ? 0 : counts.optLong("proxied");
        long blocked = counts == null ? 0 : counts.optLong("blocked");
        long direct = counts == null ? 0 : counts.optLong("direct");
        long total = proxied + blocked + direct;
        String text = String.format(Locale.forLanguageTag("ru-RU"),
            "Запросов за всё время  %,d\n\nПроксировано  %,d\nЗаблокировано  %,d\nНапрямую  %,d",
            total, proxied, blocked, direct);
        boolean warning = !bridge.statistics.isNull("warning");
        statisticsDialog.setMessage(warning ? text + "\n\n" + bridge.statistics.optString("warning") : text);
        statisticsDialog.getButton(AlertDialog.BUTTON_NEUTRAL).setEnabled(total > 0 || warning);
    }

    private void showDetails(JSONObject details) {
        List<String> paragraphs = new ArrayList<>();
        for (String key : new String[]{"title", "announcement"}) {
            if (!details.isNull(key)) {
                paragraphs.add(details.optString(key));
            }
        }
        JSONObject userInfo = details.optJSONObject("user_info");
        if (userInfo != null) {
            paragraphs.add(subscriptionUsage(userInfo));
        }
        if (!details.isNull("update_hours")) {
            paragraphs.add("Интервал обновления: " + details.optLong("update_hours") + " ч");
        }
        AlertDialog.Builder dialog = new AlertDialog.Builder(this).setTitle("О подписке")
            .setPositiveButton("Закрыть", null);
        if (!paragraphs.isEmpty()) {
            dialog.setMessage(String.join("\n\n", paragraphs));
        }
        if (!details.isNull("web_page")) {
            dialog.setNeutralButton("Страница подписки", (d, b) -> openLink(details.optString("web_page")));
        }
        if (!details.isNull("support")) {
            dialog.setNegativeButton("Поддержка", (d, b) -> openLink(details.optString("support")));
        }
        dialog.show();
    }

    private String subscriptionUsage(JSONObject userInfo) {
        List<String> lines = new ArrayList<>();
        long total = userInfo.optLong("total_bytes", -1);
        if (!userInfo.isNull("used_bytes")) {
            String traffic = "Трафик: " + formatTraffic(userInfo.optLong("used_bytes"));
            if (total > 0) {
                traffic += " / " + formatTraffic(total);
            } else if (total == 0) {
                traffic += " · Без лимита";
            }
            lines.add(traffic);
        } else if (total >= 0) {
            lines.add(total == 0 ? "Трафик без лимита" : "Лимит трафика: " + formatTraffic(total));
        }
        if (!userInfo.isNull("expires_at")) {
            long expiry = userInfo.optLong("expires_at");
            if (expiry == 0) {
                lines.add("Срок действия: бессрочно");
            } else {
                long now = Math.max(0, System.currentTimeMillis() / 1000);
                long remaining = Math.max(0, expiry - now);
                long days = remaining == 0 ? 0 : 1 + (remaining - 1) / 86400;
                lines.add("Дней осталось: " + days);
            }
        }
        return String.join("\n", lines);
    }

    private String formatTraffic(long bytes) {
        double gibibytes = bytes / 1073741824.0;
        if (bytes > 0 && gibibytes < 0.01) {
            return "<0,01 ГиБ";
        }
        return String.format(Locale.forLanguageTag("ru"), "%.2f ГиБ", gibibytes);
    }

    private void openLink(String address) {
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(address)));
        } catch (ActivityNotFoundException exception) {
            bridge.report("Не удалось открыть ссылку");
        }
    }

    private void openJournal() {
        File path = new File(bridge.data, "forby.log");
        String message;
        try {
            message = new String(Files.readAllBytes(path.toPath()), StandardCharsets.UTF_8);
            if (bridge.startupError != null) {
                message = bridge.startupError + "\n\n" + message;
            }
        } catch (IOException exception) {
            message = bridge.startupError == null ? "Журнал недоступен" : bridge.startupError;
        }
        TextView log = new TextView(this);
        log.setTypeface(Typeface.MONOSPACE);
        log.setTextIsSelectable(true);
        log.setPadding(size(R.dimen.space_xl), size(R.dimen.space_md), size(R.dimen.space_xl), size(R.dimen.space_md));
        log.setText(message);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(log);
        new AlertDialog.Builder(this).setTitle("Журнал").setView(scroll)
            .setPositiveButton("Закрыть", null).show();
    }

    private ArrayAdapter<String> adapter(String... choices) {
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this, android.R.layout.simple_spinner_item, choices);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        return adapter;
    }

    private Button button(String label) {
        Button button = new Button(this);
        button.setAllCaps(false);
        button.setStateListAnimator(null);
        button.setElevation(0);
        button.setMinHeight(size(R.dimen.touch_target));
        button.setText(label);
        return button;
    }

    private void add(LinearLayout parent, View view) {
        parent.addView(view, new LinearLayout.LayoutParams(MATCH, WRAP));
    }

    private int size(int resource) {
        return getResources().getDimensionPixelSize(resource);
    }
}
