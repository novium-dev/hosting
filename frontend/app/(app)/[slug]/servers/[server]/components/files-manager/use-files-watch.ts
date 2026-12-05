import { useEffect, useLayoutEffect, useRef, useState } from "react";

import { watchUser } from "@/lib/api";
import { normalizePath } from "@/lib/files";
import type { FileRow } from "./utils";

// Live directory listing over the daemon's files watch websocket. The daemon
// owns the work directory: navigation is sent as a command, and the path it
// reports (after symlinks, renames or deletions) is written back to the URL.

type WatchEntry =
  | {
      type: "work_directory_changed";
      path: string;
      reason: "changed" | "update" | "delete";
    }
  | { type: "reset"; data: FileRow[] }
  | { type: "add"; index: number; entry: FileRow }
  | { type: "remove"; index: number }
  | { type: "modify"; index: number; entry: FileRow }
  | { type: "move"; index: number; offset: number }
  | { type: "not_found"; path: string }
  | { type: "error" };

type WatchMessage = {
  token: string;
  data: WatchEntry[];
};

type WatchCommand =
  | { type: "reload" }
  | { type: "workdirectory"; path: string };

type WatchState = {
  serverId: string;
  files: FileRow[] | null;
  path: string | null;
  token: string | null;
};

const AUTO_RETRY_LIMIT = 5;
const AUTO_RETRY_BASE_DELAY = 2000;

function applyEntry(list: FileRow[], entry: WatchEntry) {
  switch (entry.type) {
    case "reset":
      return [...entry.data];
    case "add":
      list.splice(entry.index, 0, entry.entry);
      return list;
    case "remove":
      list.splice(entry.index, 1);
      return list;
    case "modify":
      list[entry.index] = entry.entry;
      return list;
    case "move": {
      const [moved] = list.splice(entry.index, 1);
      if (moved) {
        list.splice(entry.index + entry.offset, 0, moved);
      }
      return list;
    }
    default:
      return list;
  }
}

type FilesWatchOptions = {
  serverId: string;
  path: string;
  enabled: boolean;
  onPathChange: (path: string) => void;
  onNotFound: () => void;
};

export function useFilesWatch({
  serverId,
  path,
  enabled,
  onPathChange,
  onNotFound,
}: FilesWatchOptions) {
  const [state, setState] = useState<WatchState>({
    serverId,
    files: null,
    path: null,
    token: null,
  });
  const [attempt, setAttempt] = useState(0);

  if (state.serverId !== serverId) {
    setState({ serverId, files: null, path: null, token: null });
  }

  const autoRetriesRef = useRef(0);
  const syncRef = useRef<(() => void) | null>(null);
  const sendRef = useRef<((command: WatchCommand) => boolean) | null>(null);
  const pathRef = useRef(path);
  const handlersRef = useRef({ onPathChange, onNotFound });

  useLayoutEffect(() => {
    pathRef.current = path;
    handlersRef.current = { onPathChange, onNotFound };
  }, [path, onPathChange, onNotFound]);

  useEffect(() => {
    if (!enabled) return;

    let disposed = false;
    let socket: WebSocket | null = null;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let list: FileRow[] = [];
    let daemonPath: string | null = null;
    let token: string | null = null;
    // Path last asked of the daemon, or accepted from it.
    let target = pathRef.current;
    let pending = 0;

    const publish = () => {
      setState({
        serverId,
        files: daemonPath === null ? null : [...list],
        path: daemonPath,
        token,
      });
    };

    const scheduleRetry = () => {
      if (autoRetriesRef.current >= AUTO_RETRY_LIMIT) return;

      const delay = AUTO_RETRY_BASE_DELAY * 2 ** autoRetriesRef.current;
      autoRetriesRef.current += 1;
      retryTimer = setTimeout(() => setAttempt((value) => value + 1), delay);
    };

    const send = (command: WatchCommand) => {
      if (!socket || socket.readyState !== WebSocket.OPEN) return false;

      socket.send(JSON.stringify(command));
      return true;
    };

    const request = (next: string) => {
      if (send({ type: "workdirectory", path: next })) {
        target = next;
        pending += 1;
      }
    };

    const sync = () => {
      if (daemonPath === null) return;

      const requested = pathRef.current;
      if (requested !== target) {
        request(requested);
        return;
      }

      if (pending === 0 && daemonPath !== requested) {
        target = daemonPath;
        handlersRef.current.onPathChange(daemonPath);
      }
    };

    const handleMessage = (message: WatchMessage) => {
      token = message.token;
      let notFound = false;

      for (const entry of message.data) {
        switch (entry.type) {
          case "work_directory_changed":
            if (
              daemonPath === null &&
              entry.reason === "delete" &&
              target !== "/"
            ) {
              notFound = true;
            }
            daemonPath = normalizePath(entry.path);
            if (entry.reason === "changed") {
              pending = Math.max(0, pending - 1);
            }
            break;
          case "not_found":
            pending = Math.max(0, pending - 1);
            notFound = true;
            break;
          case "error":
            break;
          default:
            list = applyEntry(list, entry);
        }
      }

      publish();

      if (notFound && pending === 0) {
        handlersRef.current.onNotFound();
      }

      sync();
    };

    const connect = async () => {
      const initialPath = target;
      const response = await watchUser({
        path: { server_id: serverId },
        query: initialPath === "/" ? undefined : { file: initialPath },
      });
      if (disposed) return;

      const url = response.data?.url;
      if (response.error || !url) {
        scheduleRetry();
        return;
      }

      const current = new WebSocket(url);
      socket = current;

      current.onopen = () => {
        if (disposed) return;
        autoRetriesRef.current = 0;
      };

      current.onclose = () => {
        if (disposed) return;
        socket = null;
        token = null;
        publish();
        scheduleRetry();
      };

      current.onmessage = (event) => {
        if (disposed || typeof event.data !== "string") return;

        let message: WatchMessage;
        try {
          message = JSON.parse(event.data) as WatchMessage;
        } catch {
          return;
        }
        handleMessage(message);
      };
    };

    syncRef.current = sync;
    sendRef.current = send;
    void connect();

    return () => {
      disposed = true;
      clearTimeout(retryTimer);
      syncRef.current = null;
      sendRef.current = null;
      socket?.close();
    };
  }, [serverId, enabled, attempt]);

  useEffect(() => {
    syncRef.current?.();
  }, [path]);

  const reload = () => {
    if (sendRef.current?.({ type: "reload" })) return;

    autoRetriesRef.current = 0;
    setAttempt((value) => value + 1);
  };

  const current = state.serverId === serverId ? state : null;

  return {
    files: current?.files ?? null,
    path: current?.path ?? null,
    token: current?.token ?? null,
    reload,
  };
}
