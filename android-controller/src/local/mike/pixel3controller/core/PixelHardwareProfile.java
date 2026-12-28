package local.mike.pixel3controller.core;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;

/**
 * Pure Java 11 hardware compatibility matrix for Nexus & Pixel 1..10 headless recycling.
 * Contains ZERO android.* or org.json.* imports so host JDK ControllerSelfTest runs cleanly.
 */
public final class PixelHardwareProfile {
    public static final String DISPLAY_USB_C_DP_DEX = "usb_c_dp_dex";
    public static final String DISPLAY_VIRTUAL_OR_DISPLAYLINK = "virtual_display_or_displaylink";

    public final String codename;
    public final String marketingName;
    public final String generation;
    public final boolean hasRearFingerprint;
    public final boolean hasUsbCDpAltMode;
    public final boolean supportsProjectMediaOnA10To13;
    public final String bootloaderNote;
    public final String nfcHardwareNote;
    public final String bmsBatteryNote;
    public final String externalDisplayMode;

    private static final Map<String, PixelHardwareProfile> MATRIX;

    static {
        Map<String, PixelHardwareProfile> m = new LinkedHashMap<>();
        // Nexus lineup
        put(m, "hammerhead", "Nexus 5", "nexus", false, false, false,
                "Unlockable via fastboot oem unlock (no Titan M).",
                "Rear coil on back shell; keep ferrite sheet between NFC coil and custom cell.",
                "Retain original BMS/NTC board; solder 1S high-capacity cell onto B+/B-.");
        put(m, "shamu", "Nexus 6", "nexus", false, false, false,
                "Unlockable via fastboot oem unlock (no Titan M).",
                "Rear NFC coil attached to midframe/back cover.",
                "Retain original BMS/NTC board; supports larger pouch/21700 parallel packs.");
        put(m, "bullhead", "Nexus 5X", "nexus", true, false, true,
                "Unlockable; rear fingerprint survives OLED removal.",
                "Rear NFC coil near camera; mount outside 3D case away from metal cell.",
                "Retain original BMS/NTC; watch thermistor impedance.");
        put(m, "angler", "Nexus 6P", "nexus", true, false, true,
                "Unlockable; rear fingerprint survives OLED removal.",
                "Top glass visor houses NFC window; keep 3D shell plastic over antenna.",
                "Retain original BMS/NTC; avoid metal enclosure around NFC window.");

        // Pixel 1..5a
        put(m, "sailfish", "Pixel", "pixel-1", true, false, true,
                "Google/unlocked unlockable; Verizon locked.",
                "Top glass window NFC; ferrite spacer required above custom cell.",
                "Retain original BMS/NTC board for accurate fuel gauge.");
        put(m, "marlin", "Pixel XL", "pixel-1", true, false, true,
                "Google/unlocked unlockable; Verizon locked.",
                "Top glass window NFC; keep plastic clearance in 3D case.",
                "Retain original BMS/NTC board; fastboot oem off-mode-charge 0 supported.");
        put(m, "walleye", "Pixel 2", "pixel-2", true, false, true,
                "Google/unlocked unlockable; carrier variants may lock OEM unlock.",
                "NFC coil on rear window; keep clear of metal battery wrap.",
                "Retain original BMS/NTC board.");
        put(m, "taimen", "Pixel 2 XL", "pixel-2", true, false, true,
                "Google/unlocked unlockable; carrier variants may lock OEM unlock.",
                "NFC coil on rear window; mount ferrite sheet over custom cell.",
                "Retain original BMS/NTC board.");
        put(m, "blueline", "Pixel 3", "pixel-3", true, false, true,
                "Titan M present; lock bootloader to keep Google Wallet Strong Integrity.",
                "Rear NFC coil around Qi pad; peel carefully and place against outer 3D shell.",
                "Retain original BMS/NTC; 2-cell parallel 1S works well with ferrite shield.");
        put(m, "crosshatch", "Pixel 3 XL", "pixel-3", true, false, true,
                "Titan M present; rear fingerprint works without OLED; lock BL for Google Wallet.",
                "Rear NFC coil integrated with Qi sheet; place outside custom battery + ferrite.",
                "Retain original BMS/NTC board; ideal headless vlog/wallet reference device.");
        put(m, "sargo", "Pixel 3a", "pixel-3a", true, false, true,
                "Titan M present; rear fingerprint works without OLED.",
                "NFC coil mounted on rear housing; keep outer plastic thin (<2mm).",
                "Retain original BMS/NTC board.");
        put(m, "bonito", "Pixel 3a XL", "pixel-3a", true, false, true,
                "Titan M present; rear fingerprint works without OLED.",
                "NFC coil mounted on rear housing; add ferrite barrier over custom cell.",
                "Retain original BMS/NTC board.");
        put(m, "flame", "Pixel 4", "pixel-4", false, false, true,
                "Titan M present; no rear fingerprint (Face/Soli only — use BT HID PIN).",
                "Rear NFC/Qi coil under glass; relocate outside battery pack with ferrite.",
                "Retain original BMS/NTC board.");
        put(m, "coral", "Pixel 4 XL", "pixel-4", false, false, true,
                "Titan M present; no rear fingerprint (use BT HID PIN for Wallet).",
                "Rear NFC/Qi coil under glass; keep ferrite shield over custom cell.",
                "Retain original BMS/NTC board.");
        put(m, "sunfish", "Pixel 4a", "pixel-4a", true, false, true,
                "Titan M present; rear fingerprint survives OLED removal.",
                "Rear NFC coil on midframe/shell; keep clear of metal.",
                "Retain original BMS/NTC board.");
        put(m, "bramble", "Pixel 4a (5G)", "pixel-4a5g", true, false, true,
                "Titan M present; rear fingerprint survives OLED removal.",
                "Rear NFC coil on plastic back; thin 3D wall keeps POS tap fast.",
                "Retain original BMS/NTC board.");
        put(m, "redfin", "Pixel 5", "pixel-5", true, false, true,
                "Titan M present; rear fingerprint survives OLED removal.",
                "Rear NFC/Qi coil through cutout in aluminum frame; mount on outer 3D case.",
                "Retain original BMS/NTC board.");
        put(m, "barbet", "Pixel 5a (5G)", "pixel-5a", true, false, true,
                "Titan M present; rear fingerprint survives OLED removal.",
                "Rear NFC coil; avoid metal backplate covering antenna window.",
                "Retain original BMS/NTC board.");

        // Pixel 6..7a (in-display FP, no DP Alt Mode)
        put(m, "oriole", "Pixel 6", "pixel-6", false, false, true,
                "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.",
                "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.",
                "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked.");
        put(m, "raven", "Pixel 6 Pro", "pixel-6", false, false, true,
                "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.",
                "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.",
                "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked.");
        put(m, "bluejay", "Pixel 6a", "pixel-6a", false, false, true,
                "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.",
                "Rear NFC coil on back cover; keep ferrite sheet above cell.",
                "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked.");
        put(m, "panther", "Pixel 7", "pixel-7", false, false, true,
                "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.",
                "Rear NFC/Qi coil; ferrite spacer required over custom battery.",
                "Retain original BMS/NTC; KernelSU supported when unlocked.");
        put(m, "cheetah", "Pixel 7 Pro", "pixel-7", false, false, true,
                "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.",
                "Rear NFC/Qi coil; ferrite spacer required over custom battery.",
                "Retain original BMS/NTC; KernelSU supported when unlocked.");
        put(m, "lynx", "Pixel 7a", "pixel-7a", false, false, true,
                "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.",
                "Rear NFC/Qi coil; ferrite spacer required over custom battery.",
                "Retain original BMS/NTC; KernelSU supported when unlocked.");
        put(m, "felix", "Pixel Fold", "pixel-fold", false, false, true,
                "Titan M2; power-button FP survives OLED removal if flex stays intact!",
                "Rear NFC/Qi coil on non-screen half; keep ferrite sheet over custom cell.",
                "Retain BOTH original BMS/NTC boards (dual-cell chassis).");

        // Pixel 8..10 (USB-C DisplayPort Alt Mode Desktop Mode!)
        put(m, "shiba", "Pixel 8", "pixel-8", false, true, false,
                "Titan M2; A14+ native USB-C DP Alt Mode Desktop Mode (DeX-like).",
                "Rear NFC/Qi coil; keep outer 3D case plastic + ferrite over cell.",
                "Retain original BMS/NTC; USB-C HDMI capture dongle shows lockscreen without ADB.");
        put(m, "husky", "Pixel 8 Pro", "pixel-8", false, true, false,
                "Titan M2; A14+ native USB-C DP Alt Mode Desktop Mode (DeX-like).",
                "Rear NFC/Qi coil; keep outer 3D case plastic + ferrite over cell.",
                "Retain original BMS/NTC; supports KernelSU + charge limit sysfs when rooted.");
        put(m, "akita", "Pixel 8a", "pixel-8a", false, true, false,
                "Titan M2; USB-C DP Alt Mode enabled in Android 14 QPR3+/15+.",
                "Rear NFC/Qi coil; keep ferrite sheet between coil and custom battery.",
                "Retain original BMS/NTC; great low-cost DeX/vlog chassis.");
        put(m, "tokay", "Pixel 9", "pixel-9", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "caiman", "Pixel 9 Pro", "pixel-9", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "komodo", "Pixel 9 Pro XL", "pixel-9", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "comet", "Pixel 9 Pro Fold", "pixel-9-fold", false, true, false,
                "Titan M2; power-button FP + native USB-C DP Alt Mode Desktop Mode.",
                "Rear NFC/Qi coil; keep ferrite sheet between coil and custom cell.",
                "Retain original dual-cell BMS/NTC boards.");
        put(m, "frankel", "Pixel 10", "pixel-10", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "blazer", "Pixel 10 Pro", "pixel-10", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "mustang", "Pixel 10 Pro XL", "pixel-10", false, true, false,
                "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.",
                "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.",
                "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI.");
        put(m, "rango", "Pixel 10 Pro Fold", "pixel-10-fold", false, true, false,
                "Titan M2; power-button FP + native USB-C DP Alt Mode Desktop Mode.",
                "Rear Qi2/NFC coil; keep ferrite shield between coil and custom cell.",
                "Retain original dual-cell BMS/NTC boards.");

        MATRIX = Collections.unmodifiableMap(m);
    }

    private static void put(
            Map<String, PixelHardwareProfile> map,
            String codename,
            String marketingName,
            String generation,
            boolean hasRearFp,
            boolean hasDpAlt,
            boolean supportsProjMedia,
            String bootloaderNote,
            String nfcNote,
            String bmsNote
    ) {
        map.put(codename, new PixelHardwareProfile(
                codename,
                marketingName,
                generation,
                hasRearFp,
                hasDpAlt,
                supportsProjMedia,
                bootloaderNote,
                nfcNote,
                bmsNote,
                hasDpAlt ? DISPLAY_USB_C_DP_DEX : DISPLAY_VIRTUAL_OR_DISPLAYLINK
        ));
    }

    public PixelHardwareProfile(
            String codename,
            String marketingName,
            String generation,
            boolean hasRearFingerprint,
            boolean hasUsbCDpAltMode,
            boolean supportsProjectMediaOnA10To13,
            String bootloaderNote,
            String nfcHardwareNote,
            String bmsBatteryNote,
            String externalDisplayMode
    ) {
        this.codename = codename;
        this.marketingName = marketingName;
        this.generation = generation;
        this.hasRearFingerprint = hasRearFingerprint;
        this.hasUsbCDpAltMode = hasUsbCDpAltMode;
        this.supportsProjectMediaOnA10To13 = supportsProjectMediaOnA10To13;
        this.bootloaderNote = bootloaderNote;
        this.nfcHardwareNote = nfcHardwareNote;
        this.bmsBatteryNote = bmsBatteryNote;
        this.externalDisplayMode = externalDisplayMode;
    }

    public static PixelHardwareProfile lookup(String rawCodename) {
        String key = rawCodename == null ? "" : rawCodename.trim().toLowerCase(Locale.ROOT);
        PixelHardwareProfile hit = MATRIX.get(key);
        if (hit != null) {
            return hit;
        }
        String display = key.isEmpty() ? "Android Device" : "Android (" + key + ")";
        return new PixelHardwareProfile(
                key.isEmpty() ? "generic" : key,
                display,
                "generic",
                false,
                false,
                true,
                "Check OEM unlock availability for root module; Zero-ADB Appliance works on all Android 8+.",
                "If device has rear NFC, keep ferrite sheet between NFC coil and custom cell.",
                "Retain original BMS/NTC protection circuit when replacing lithium cell.",
                DISPLAY_VIRTUAL_OR_DISPLAYLINK
        );
    }

    public static Map<String, PixelHardwareProfile> allKnownProfiles() {
        return MATRIX;
    }

    public String toJson() {
        return "{"
                + "\"codename\":" + quote(codename)
                + ",\"marketingName\":" + quote(marketingName)
                + ",\"generation\":" + quote(generation)
                + ",\"hasRearFingerprint\":" + hasRearFingerprint
                + ",\"hasUsbCDpAltMode\":" + hasUsbCDpAltMode
                + ",\"supportsProjectMediaOnA10To13\":" + supportsProjectMediaOnA10To13
                + ",\"externalDisplayMode\":" + quote(externalDisplayMode)
                + ",\"bootloaderNote\":" + quote(bootloaderNote)
                + ",\"nfcHardwareNote\":" + quote(nfcHardwareNote)
                + ",\"bmsBatteryNote\":" + quote(bmsBatteryNote)
                + "}";
    }

    static String quote(String s) {
        if (s == null) return "\"\"";
        StringBuilder sb = new StringBuilder(s.length() + 2);
        sb.append('"');
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"': sb.append("\\\""); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format(Locale.ROOT, "\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        sb.append('"');
        return sb.toString();
    }
}
