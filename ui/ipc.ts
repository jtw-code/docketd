// All desktop mutations share the same quit and update barrier. Reads and
// changes arriving from an independent MCP client do not block navigation.
let writes = 0;
let leaving = false;
export const readOnly =
  /^(list_|get_|search_|aggregate_|validate_|run_saved_view)/;
export const pendingChanges = () => writes !== 0;

function mutates(cmd: string, args?: object) {
  const data = args as
    | {
        operation?: { op: string };
        input?: { action: string };
        enabled?: boolean;
      }
    | undefined;
  if (cmd === "ticket") return !readOnly.test(data?.operation?.op ?? "");
  if (cmd === "workspace_manage")
    return !/^(list_|search_|export_|whoami$)/.test(data?.input?.action ?? "");
  if (cmd === "login_start") return data?.enabled !== undefined;
  return (
    cmd === "archive" ||
    (cmd.startsWith("workspace_") &&
      !["workspace_list", "workspace_sign_in_cancel"].includes(cmd))
  );
}

export async function invoke<T>(cmd: string, args?: object): Promise<T> {
  const write = mutates(cmd, args);
  if (write && leaving)
    throw Error("Docketd is preparing to close. Try again if you cancel.");
  if (write) writes++;
  try {
    return await window.__TAURI__.core.invoke<T>(cmd, args);
  } finally {
    if (write) writes--;
  }
}

// Acquire synchronously after confirmation, before handing control to native
// code. A failed handoff must always allow the user to continue working.
export async function leaveWhenReady(action: () => Promise<void>) {
  if (leaving || pendingChanges()) return false;
  leaving = true;
  try {
    await action();
    return true;
  } finally {
    leaving = false;
  }
}
