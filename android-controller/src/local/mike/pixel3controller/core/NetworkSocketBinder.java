package local.mike.pixel3controller.core;

import java.io.IOException;
import java.net.DatagramSocket;
import java.net.Socket;

/**
 * Optional network binding hook allowing LAN sockets to bypass active VPN interfaces
 * by binding directly to the Wi-Fi transport network.
 */
public interface NetworkSocketBinder {
    void bindSocket(Socket socket);
    void bindDatagramSocket(DatagramSocket socket);

    default Socket createBoundSocket() throws IOException {
        Socket sock = new Socket();
        bindSocket(sock);
        return sock;
    }

    default Socket createBoundSocketForTarget(String targetIp) throws IOException {
        return createBoundSocket();
    }

    default boolean isLastBindBlockedByVpn() {
        return false;
    }

    default String getLastBindError() {
        return "";
    }

    default boolean lastCreateUsedUnboundFallback() {
        return false;
    }
}
