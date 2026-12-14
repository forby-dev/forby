package org.forby.client;

import android.app.PendingIntent;
import android.content.Intent;
import android.net.VpnService;
import android.os.Build;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;

public final class ConnectionTileService extends TileService {
    private static ConnectionTileService listening;
    private String shownNetwork;

    @Override public void onStartListening() {
        super.onStartListening();
        listening = this;
        shownNetwork = null;
        updateTile(Bridge.running());
    }

    @Override public void onStopListening() {
        stopListening();
        super.onStopListening();
    }

    @Override public void onDestroy() {
        stopListening();
        super.onDestroy();
    }

    private void stopListening() {
        if (listening == this) {
            listening = null;
        }
    }

    static void connectionChanged(Bridge bridge) {
        if (listening != null) {
            listening.updateTile(bridge);
        }
    }

    private void updateTile(Bridge bridge) {
        Tile tile = getQsTile();
        String network = bridge == null ? Bridge.OFFLINE : bridge.network;
        if (tile == null || network.equals(shownNetwork)) {
            return;
        }
        shownNetwork = network;
        int state = Tile.STATE_UNAVAILABLE;
        String subtitle;
        switch (network) {
            case Bridge.ONLINE:
                state = Tile.STATE_ACTIVE;
                subtitle = "Подключено";
                break;
            case Bridge.OFFLINE:
                state = Tile.STATE_INACTIVE;
                subtitle = "Отключено";
                break;
            case Bridge.CONNECTING:
                subtitle = "Подключаем…";
                break;
            default:
                subtitle = "Отключаем…";
                break;
        }
        tile.setState(state);
        if (Build.VERSION.SDK_INT >= 29) {
            tile.setSubtitle(subtitle);
        }
        tile.updateTile();
    }

    @Override public void onClick() {
        super.onClick();
        if (isLocked()) {
            unlockAndRun(this::toggle);
        } else {
            toggle();
        }
    }

    private void toggle() {
        Bridge bridge = Bridge.running();
        if (bridge == null) {
            openApp();
        } else if (Bridge.ONLINE.equals(bridge.network)) {
            bridge.disconnect();
        } else if (Bridge.OFFLINE.equals(bridge.network)) {
            boolean tun = "Tun".equals(bridge.preferredMode);
            if (!bridge.ready || bridge.busy || bridge.profileName(bridge.selectedRow) == null
                    || (tun && VpnService.prepare(this) != null)
                    || !bridge.startConnection(tun, bridge.revision, bridge.selectedRow)) {
                openApp();
            }
        }
    }

    @SuppressWarnings("deprecation")
    private void openApp() {
        Intent intent = new Intent(this, MainActivity.class)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE));
        } else {
            startActivityAndCollapse(intent);
        }
    }
}
