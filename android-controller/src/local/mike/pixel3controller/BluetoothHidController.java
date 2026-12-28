package local.mike.pixel3controller;

import android.Manifest;
import android.annotation.SuppressLint;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothHidDevice;
import android.bluetooth.BluetoothHidDeviceAppSdpSettings;
import android.bluetooth.BluetoothProfile;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;
import android.util.Log;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Set;
import java.util.concurrent.Executors;

/**
 * Official Android 9+ (API 28+) BluetoothHidDevice composite Keyboard + Mouse controller.
 * Enables zero-ADB, zero-Root PIN entry (Google Wallet unlock!) and Desktop Mode control
 * on headless Nexus/Pixel devices.
 */
public final class BluetoothHidController {
    private static final String TAG = "OmniBtHid";
    private static final byte REPORT_ID_KEYBOARD = 1;
    private static final byte REPORT_ID_MOUSE = 2;

    // Composite HID descriptor: Report ID 1 (8-byte Boot Keyboard), Report ID 2 (4-byte Relative Mouse)
    private static final byte[] HID_DESCRIPTOR = new byte[] {
            // Keyboard
            0x05, 0x01, 0x09, 0x06, (byte) 0xA1, 0x01, (byte) 0x85, REPORT_ID_KEYBOARD,
            0x05, 0x07, 0x19, (byte) 0xE0, 0x29, (byte) 0xE7, 0x15, 0x00,
            0x25, 0x01, 0x75, 0x01, (byte) 0x95, 0x08, (byte) 0x81, 0x02,
            (byte) 0x95, 0x01, 0x75, 0x08, (byte) 0x81, 0x01,
            (byte) 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65,
            0x05, 0x07, 0x19, 0x00, 0x29, 0x65, (byte) 0x81, 0x00,
            (byte) 0xC0,
            // Mouse
            0x05, 0x01, 0x09, 0x02, (byte) 0xA1, 0x01, (byte) 0x85, REPORT_ID_MOUSE,
            0x09, 0x01, (byte) 0xA1, 0x00,
            0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00,
            0x25, 0x01, (byte) 0x95, 0x03, 0x75, 0x01, (byte) 0x81, 0x02,
            (byte) 0x95, 0x01, 0x75, 0x05, (byte) 0x81, 0x01,
            0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38,
            0x15, (byte) 0x81, 0x25, 0x7F, 0x75, 0x08, (byte) 0x95, 0x03,
            (byte) 0x81, 0x06,
            (byte) 0xC0, (byte) 0xC0
    };

    public interface StatusListener {
        void onHidStatus(String message, boolean connected);
    }

    private final Context appCtx;
    private final StatusListener listener;
    private BluetoothHidDevice hidDevice;
    private BluetoothDevice connectedDevice;
    private volatile boolean registered = false;

    public BluetoothHidController(Context ctx, StatusListener listener) {
        this.appCtx = ctx.getApplicationContext();
        this.listener = listener;
    }

    public static boolean isSupported() {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
                && BluetoothAdapter.getDefaultAdapter() != null;
    }

    public boolean hasConnectPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            return appCtx.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                    == PackageManager.PERMISSION_GRANTED;
        }
        return true;
    }

    @SuppressLint("MissingPermission")
    public List<BluetoothDevice> getBondedDevices() {
        if (!isSupported() || !hasConnectPermission()) return Collections.emptyList();
        BluetoothAdapter adapter = BluetoothAdapter.getDefaultAdapter();
        if (adapter == null) return Collections.emptyList();
        Set<BluetoothDevice> bonded = adapter.getBondedDevices();
        if (bonded == null) return Collections.emptyList();
        return new ArrayList<>(bonded);
    }

    @SuppressLint("MissingPermission")
    public void connect(String macAddress) {
        if (!isSupported()) {
            emit("Thiết bị không hỗ trợ Bluetooth HID (cần Android 9+).", false);
            return;
        }
        if (!hasConnectPermission()) {
            emit("Chưa cấp quyền BLUETOOTH_CONNECT.", false);
            return;
        }
        BluetoothAdapter adapter = BluetoothAdapter.getDefaultAdapter();
        if (adapter == null || !adapter.isEnabled()) {
            emit("Vui lòng bật Bluetooth trước.", false);
            return;
        }
        final BluetoothDevice target;
        try {
            target = adapter.getRemoteDevice(macAddress);
        } catch (IllegalArgumentException e) {
            emit("Địa chỉ MAC không hợp lệ.", false);
            return;
        }

        if (hidDevice != null && registered) {
            hidDevice.connect(target);
            emit("Đang kết nối HID tới " + target.getName() + "...", false);
            return;
        }

        adapter.getProfileProxy(appCtx, new BluetoothProfile.ServiceListener() {
            @Override
            public void onServiceConnected(int profile, BluetoothProfile proxy) {
                if (profile != BluetoothProfile.HID_DEVICE) return;
                hidDevice = (BluetoothHidDevice) proxy;
                BluetoothHidDeviceAppSdpSettings sdp = new BluetoothHidDeviceAppSdpSettings(
                        "Omni-Cute HID",
                        "Zero-ADB Keyboard & Mouse",
                        "Omni-Cute",
                        BluetoothHidDevice.SUBCLASS1_COMBO,
                        HID_DESCRIPTOR
                );
                hidDevice.registerApp(sdp, null, null, Executors.newSingleThreadExecutor(),
                        new BluetoothHidDevice.Callback() {
                            @Override
                            public void onAppStatusChanged(BluetoothDevice plugged, boolean reg) {
                                registered = reg;
                                if (reg) {
                                    hidDevice.connect(target);
                                    emit("Đang kết nối HID tới " + safeName(target) + "...", false);
                                } else {
                                    emit("Bluetooth HID đã hủy đăng ký.", false);
                                }
                            }

                            @Override
                            public void onConnectionStateChanged(BluetoothDevice device, int state) {
                                if (state == BluetoothProfile.STATE_CONNECTED) {
                                    connectedDevice = device;
                                    emit("Đã nối BT HID: " + safeName(device), true);
                                } else if (state == BluetoothProfile.STATE_DISCONNECTED) {
                                    if (connectedDevice != null && connectedDevice.equals(device)) {
                                        connectedDevice = null;
                                    }
                                    emit("Đã ngắt BT HID: " + safeName(device), false);
                                }
                            }
                        });
            }

            @Override
            public void onServiceDisconnected(int profile) {
                registered = false;
                connectedDevice = null;
                hidDevice = null;
                emit("Mất kết nối dịch vụ Bluetooth HID.", false);
            }
        }, BluetoothProfile.HID_DEVICE);
    }

    @SuppressLint("MissingPermission")
    public void disconnect() {
        if (!isSupported() || !hasConnectPermission()) return;
        try {
            if (hidDevice != null && connectedDevice != null) {
                hidDevice.disconnect(connectedDevice);
            }
            if (hidDevice != null && registered) {
                hidDevice.unregisterApp();
            }
            BluetoothAdapter adapter = BluetoothAdapter.getDefaultAdapter();
            if (adapter != null && hidDevice != null) {
                adapter.closeProfileProxy(BluetoothProfile.HID_DEVICE, hidDevice);
            }
        } catch (Throwable ignored) {}
        connectedDevice = null;
        registered = false;
        hidDevice = null;
        emit("Đã ngắt Bluetooth HID.", false);
    }

    @SuppressLint("MissingPermission")
    public boolean sendKeycode(int usage, int modifiers) {
        if (hidDevice == null || connectedDevice == null || !hasConnectPermission()) return false;
        byte[] down = new byte[] { (byte) modifiers, 0, (byte) usage, 0, 0, 0, 0, 0 };
        byte[] up = new byte[8];
        boolean ok1 = hidDevice.sendReport(connectedDevice, REPORT_ID_KEYBOARD, down);
        try { Thread.sleep(16L); } catch (InterruptedException ignored) {}
        boolean ok2 = hidDevice.sendReport(connectedDevice, REPORT_ID_KEYBOARD, up);
        return ok1 && ok2;
    }

    public boolean sendText(String text, boolean pressEnter) {
        if (text == null) return false;
        boolean ok = true;
        for (int i = 0; i < text.length(); i++) {
            int[] map = asciiToHid(text.charAt(i));
            if (map != null) {
                ok &= sendKeycode(map[0], map[1]);
            }
        }
        if (pressEnter) {
            ok &= sendKeycode(0x28, 0);
        }
        return ok;
    }

    @SuppressLint("MissingPermission")
    public boolean sendMouseMove(int dx, int dy, int buttons, int wheel) {
        if (hidDevice == null || connectedDevice == null || !hasConnectPermission()) return false;
        byte[] report = new byte[] {
                (byte) (buttons & 0x07),
                (byte) Math.max(-127, Math.min(127, dx)),
                (byte) Math.max(-127, Math.min(127, dy)),
                (byte) Math.max(-127, Math.min(127, wheel))
        };
        return hidDevice.sendReport(connectedDevice, REPORT_ID_MOUSE, report);
    }

    @SuppressLint("MissingPermission")
    private static String safeName(BluetoothDevice dev) {
        if (dev == null) return "";
        try {
            String n = dev.getName();
            return (n == null || n.isEmpty()) ? dev.getAddress() : n;
        } catch (Throwable ignored) {
            return "";
        }
    }

    private void emit(String msg, boolean connected) {
        Log.i(TAG, msg);
        if (listener != null) {
            listener.onHidStatus(msg, connected);
        }
    }

    private static int[] asciiToHid(char c) {
        if (c >= 'a' && c <= 'z') return new int[] { 0x04 + (c - 'a'), 0x00 };
        if (c >= 'A' && c <= 'Z') return new int[] { 0x04 + (c - 'A'), 0x02 };
        if (c >= '1' && c <= '9') return new int[] { 0x1E + (c - '1'), 0x00 };
        switch (c) {
            case '0': return new int[] { 0x27, 0x00 };
            case '\n': case '\r': return new int[] { 0x28, 0x00 };
            case '\b': return new int[] { 0x2A, 0x00 };
            case '\t': return new int[] { 0x2B, 0x00 };
            case ' ': return new int[] { 0x2C, 0x00 };
            case '-': return new int[] { 0x2D, 0x00 };
            case '_': return new int[] { 0x2D, 0x02 };
            case '=': return new int[] { 0x2E, 0x00 };
            case '+': return new int[] { 0x2E, 0x02 };
            case '.': return new int[] { 0x37, 0x00 };
            case ',': return new int[] { 0x36, 0x00 };
            case '/': return new int[] { 0x38, 0x00 };
            case '?': return new int[] { 0x38, 0x02 };
            case ':': return new int[] { 0x33, 0x02 };
            case ';': return new int[] { 0x33, 0x00 };
            case '@': return new int[] { 0x1F, 0x02 };
            case '!': return new int[] { 0x1E, 0x02 };
            case '#': return new int[] { 0x20, 0x02 };
            case '$': return new int[] { 0x21, 0x02 };
            case '%': return new int[] { 0x22, 0x02 };
            case '&': return new int[] { 0x24, 0x02 };
            case '*': return new int[] { 0x25, 0x02 };
            case '(': return new int[] { 0x26, 0x02 };
            case ')': return new int[] { 0x27, 0x02 };
            default: return null;
        }
    }
}
