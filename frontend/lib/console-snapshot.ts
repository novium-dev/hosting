import { serverTerminal } from "@/lib/api";

const SNAPSHOT_TIMEOUT = 4000;
const SNAPSHOT_LIMIT = 1024 * 1024;

export async function captureConsoleHistory(
  serverId: string,
): Promise<string | null> {
  const response = await serverTerminal({ path: { server_id: serverId } });
  const url = response.data;
  if (response.error || !url) return null;

  return new Promise((resolve) => {
    const socket = new WebSocket(url);
    socket.binaryType = "arraybuffer";
    let settled = false;

    const finish = (value: string | null) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.close();
      resolve(value === null ? null : value.slice(-SNAPSHOT_LIMIT));
    };

    const timer = setTimeout(() => finish(null), SNAPSHOT_TIMEOUT);

    socket.onmessage = (event) => {
      const data: unknown = event.data;
      if (typeof data === "string") {
        finish(data);
      } else if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) {
        finish(new TextDecoder().decode(data));
      } else {
        finish(null);
      }
    };
    socket.onerror = () => finish(null);
    socket.onclose = () => finish(null);
  });
}
