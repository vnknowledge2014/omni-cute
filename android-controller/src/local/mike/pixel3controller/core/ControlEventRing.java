package local.mike.pixel3controller.core;

import java.util.ArrayList;
import java.util.List;

/**
 * LMAX-inspired 256-slot pre-allocated ring buffer with smart conflation for touch, pinch,
 * scroll, and keepalive control commands.
 */
public final class ControlEventRing {
    public static final int CTRL_MAGIC = 0x55445043; // "UDPC"
    public static final int CAPACITY = 256;
    private static final int MASK = CAPACITY - 1;

    public static final int CMD_DOWN = 1;
    public static final int CMD_MOVE = 2;
    public static final int CMD_UP = 3;
    public static final int CMD_SCROLL = 4;
    public static final int CMD_KEY = 5;
    public static final int CMD_REQUEST_IDR = 6;
    public static final int CMD_SCREEN_POWER = 7;
    public static final int CMD_KEEPALIVE = 8;
    public static final int CMD_TEXT_PASTE = 9;
    public static final int CMD_STOP = 10;
    public static final int CMD_PINCH_DOWN = 11;
    public static final int CMD_PINCH_MOVE = 12;
    public static final int CMD_PINCH_UP = 13;
    public static final int CMD_ROTATE = 14;
    public static final int CMD_COPY_SYNC = 15;
    public static final int CMD_GET_CLIPBOARD = 16;
    public static final int CMD_PING = 17;
    public static final int CMD_SET_CLIPBOARD = 18;
    public static final int CMD_SET_VM_DISPLAY = 19;
    public static final int CMD_SET_AUDIO_CONFIG = 20;
    public static final int CMD_SET_AUDIO_SYNC_OFFSET = 21;
    public static final int CMD_SET_ORIENTATION = 22;
    public static final int CMD_RECEIVER_STATUS = 23;
    public static final int CMD_NACK_IDR = 24;
    public static final int CMD_SET_MULTICAST = 25;
    public static final int CMD_INJECT_LOCATION = 26;
    public static final int CMD_LAUNCH_PACKAGE = 27;
    public static final int CMD_DISMISS_NOTIF = 29;
    public static final int CMD_COMMIT_TEXT = 30;
    public static final int CMD_WAKE_UNLOCK = 31;
    public static final int CMD_TYPE_SECRET = 32;
    public static final int CMD_SET_BITRATE = 33;
    public static final int CMD_SET_VIDEO_CODEC = 34;
    public static final int CMD_SET_VIRTUAL_DISPLAY = 35;
    public static final int CMD_SET_CAMERA_STREAM = 36;
    public static final int CMD_GAMEPAD_EVENT = 37;
    public static final int CMD_SET_THERMAL_POLICY = 38;
    public static final int CMD_SET_RELAY_TARGET = 39;

    public static final class Event {
        public int seq;
        public int cmd;
        public int p1;
        public int p2;
        public int p3;
        public byte[] textBytes;

        public void set(int seq, int cmd, int p1, int p2, int p3, byte[] textBytes) {
            this.seq = seq;
            this.cmd = cmd;
            this.p1 = p1;
            this.p2 = p2;
            this.p3 = p3;
            this.textBytes = textBytes;
        }

        public void copyFrom(Event other) {
            this.seq = other.seq;
            this.cmd = other.cmd;
            this.p1 = other.p1;
            this.p2 = other.p2;
            this.p3 = other.p3;
            this.textBytes = other.textBytes;
        }
    }

    private final Event[] slots = new Event[CAPACITY];
    private int readIdx = 0;
    private int writeIdx = 0;

    public ControlEventRing() {
        for (int i = 0; i < CAPACITY; i++) {
            slots[i] = new Event();
        }
    }

    public boolean isEmpty() {
        return readIdx == writeIdx;
    }

    public int count() {
        return writeIdx - readIdx;
    }

    public void push(int seq, int cmd, int p1, int p2, int p3, byte[] textBytes) {
        if (writeIdx - readIdx >= CAPACITY) {
            if ((cmd == CMD_MOVE || cmd == CMD_PINCH_MOVE) && writeIdx > readIdx) {
                int lastPos = (writeIdx - 1) & MASK;
                if (slots[lastPos].cmd == cmd) {
                    slots[lastPos].set(seq, cmd, p1, p2, p3, textBytes);
                    return;
                }
            }
            if (cmd == CMD_KEEPALIVE) {
                return;
            }
            slots[readIdx & MASK].textBytes = null;
            readIdx++;
        }
        slots[writeIdx & MASK].set(seq, cmd, p1, p2, p3, textBytes);
        writeIdx++;
    }

    public void drain(List<Event> out) {
        while (readIdx < writeIdx) {
            int pos = readIdx & MASK;
            Event copy = new Event();
            copy.copyFrom(slots[pos]);
            out.add(copy);
            slots[pos].textBytes = null;
            readIdx++;
        }
    }

    public static void coalesce(List<Event> input, List<Event> out) {
        out.clear();
        for (int i = 0; i < input.size(); i++) {
            Event ev = input.get(i);
            if (!out.isEmpty()) {
                Event last = out.get(out.size() - 1);
                if (ev.cmd == CMD_MOVE && last.cmd == CMD_MOVE) {
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    last.p2 = ev.p2;
                    continue;
                }
                if (ev.cmd == CMD_PINCH_MOVE && last.cmd == CMD_PINCH_MOVE) {
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    last.p2 = ev.p2;
                    continue;
                }
                if (ev.cmd == CMD_SCROLL && last.cmd == CMD_SCROLL) {
                    long vSum = (long) last.p2 + (long) ev.p2;
                    long hSum = (long) last.p3 + (long) ev.p3;
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    last.p2 = (int) Math.max(Integer.MIN_VALUE, Math.min(Integer.MAX_VALUE, vSum));
                    last.p3 = (int) Math.max(Integer.MIN_VALUE, Math.min(Integer.MAX_VALUE, hSum));
                    continue;
                }
                if ((ev.cmd == CMD_KEEPALIVE || ev.cmd == CMD_REQUEST_IDR) && last.cmd == ev.cmd) {
                    last.seq = ev.seq;
                    continue;
                }
                if (ev.cmd == CMD_SET_AUDIO_SYNC_OFFSET && last.cmd == CMD_SET_AUDIO_SYNC_OFFSET) {
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    continue;
                }
                if (ev.cmd == CMD_RECEIVER_STATUS && last.cmd == CMD_RECEIVER_STATUS) {
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    last.p2 = ev.p2;
                    last.p3 = ev.p3;
                    continue;
                }
                if (ev.cmd == CMD_INJECT_LOCATION && last.cmd == CMD_INJECT_LOCATION) {
                    last.seq = ev.seq;
                    last.p1 = ev.p1;
                    last.p2 = ev.p2;
                    last.p3 = ev.p3;
                    continue;
                }
            }
            Event copy = new Event();
            copy.copyFrom(ev);
            out.add(copy);
        }
    }

    public static boolean isVariablePayloadCmd(int cmd) {
        return cmd == CMD_TEXT_PASTE
                || cmd == CMD_SET_CLIPBOARD
                || cmd == CMD_LAUNCH_PACKAGE
                || cmd == CMD_DISMISS_NOTIF
                || cmd == CMD_COMMIT_TEXT
                || cmd == CMD_TYPE_SECRET
                || cmd == CMD_SET_VIRTUAL_DISPLAY;
    }

    public static int serialize(List<Event> events, byte[][] txBufRef) {
        int needed = 0;
        for (int i = 0; i < events.size(); i++) {
            Event ev = events.get(i);
            if (isVariablePayloadCmd(ev.cmd) && ev.textBytes != null) {
                needed += 16 + Math.min(ev.textBytes.length, 16384);
            } else {
                needed += 24;
            }
        }
        if (needed <= 0) return 0;

        byte[] txBuf = txBufRef[0];
        if (txBuf == null || txBuf.length < needed) {
            int newCap = (txBuf == null) ? needed : Math.max(needed, txBuf.length * 2);
            txBuf = new byte[newCap];
            txBufRef[0] = txBuf;
        }

        int pos = 0;
        for (int i = 0; i < events.size(); i++) {
            Event ev = events.get(i);
            pos = putIntBE(txBuf, pos, CTRL_MAGIC);
            pos = putIntBE(txBuf, pos, ev.seq);
            pos = putIntBE(txBuf, pos, ev.cmd);
            if (isVariablePayloadCmd(ev.cmd) && ev.textBytes != null) {
                int take = Math.min(ev.textBytes.length, 16384);
                pos = putIntBE(txBuf, pos, take);
                if (take > 0) {
                    System.arraycopy(ev.textBytes, 0, txBuf, pos, take);
                    pos += take;
                }
            } else {
                pos = putIntBE(txBuf, pos, ev.p1);
                pos = putIntBE(txBuf, pos, ev.p2);
                pos = putIntBE(txBuf, pos, ev.p3);
            }
        }
        return pos;
    }

    public static List<Event> makeDrainList() {
        return new ArrayList<>(CAPACITY);
    }

    private static int putIntBE(byte[] b, int pos, int val) {
        b[pos] = (byte) ((val >>> 24) & 0xFF);
        b[pos + 1] = (byte) ((val >>> 16) & 0xFF);
        b[pos + 2] = (byte) ((val >>> 8) & 0xFF);
        b[pos + 3] = (byte) (val & 0xFF);
        return pos + 4;
    }
}
