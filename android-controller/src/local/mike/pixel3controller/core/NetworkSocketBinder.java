package local.mike.pixel3controller.core;

import java.net.DatagramSocket;
import java.net.Socket;

/**
 * Optional network binding hook allowing LAN sockets to bypass active VPN interfaces
 * by binding directly to the Wi-Fi transport network.
 */
public interface NetworkSocketBinder {
    void bindSocket(Socket socket);
    void bindDatagramSocket(DatagramSocket socket);
}
