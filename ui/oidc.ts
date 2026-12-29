import { invoke } from "./ipc.js";
// Only the short-lived code and a local dialog handle enter the webview.
// Browser destinations, server flow IDs, proofs and sessions stay in Rust.
export function browserLogin(form: HTMLFormElement, message: HTMLElement) {
  const token = form.querySelector<HTMLInputElement>("#workspaceToken")!;
  const name = form.querySelector<HTMLInputElement>("#workspaceName")!;
  const endpoint = form.querySelector<HTMLInputElement>("#workspaceEndpoint")!;
  const test = form.querySelector<HTMLButtonElement>("#testWorkspace")!;
  const submit = form.querySelector<HTMLButtonElement>(
    'button[type="submit"]',
  )!;
  const tokenLabel = token.closest("label")!;
  const tokenHelp = tokenLabel.nextElementSibling as HTMLElement;
  const method = document.createElement("select");
  method.append(
    new Option("Personal token", "token"),
    new Option("System browser", "browser"),
  );
  const label = document.createElement("label");
  label.append("Sign-in method", method);
  tokenLabel.before(label);
  const help = document.createElement("p");
  const code = document.createElement("input");
  code.type = "password";
  code.autocomplete = "off";
  code.spellcheck = false;
  code.pattern = "[a-fA-F0-9]{32}";
  code.maxLength = 32;
  const codeLabel = document.createElement("label");
  codeLabel.append("One-time code", code);
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.textContent = "Cancel sign-in";
  message.before(help, codeLabel);
  test.after(cancel);

  let handle: string | undefined;
  let timeout: number | undefined;
  let generation = 0;
  let existing = false;
  let locked = false;
  function render() {
    const browser = method.value === "browser";
    tokenLabel.hidden = tokenHelp.hidden = browser;
    // The shared stylesheet explicitly gives all labels display:block.
    tokenLabel.style.display = browser ? "none" : "";
    token.required = !browser && !existing;
    test.hidden = browser;
    help.hidden = !browser;
    help.textContent = handle
      ? "Finish in your browser. If you don’t return automatically, paste the 32-character code here within five minutes. Never share it."
      : "Check the HTTPS server address before continuing. Your default browser will open to sign you in and save this workspace.";
    codeLabel.hidden = cancel.hidden = !handle;
    codeLabel.style.display = handle ? "" : "none";
    code.required = !!handle;
    name.disabled = endpoint.disabled = !!handle;
    method.disabled = !!handle || locked;
    submit.textContent = !browser
      ? "Save workspace"
      : handle
        ? "Finish sign-in"
        : "Sign in with browser";
  }
  function cancelHandle(value: string) {
    // Native cancellation always consumes the local flow. If offline, the
    // original server also expires it independently after five minutes.
    void invoke("workspace_sign_in_cancel", { handle: value }).catch(() => {});
  }
  function reset() {
    generation++;
    window.clearTimeout(timeout);
    code.value = "";
    if (handle) cancelHandle(handle);
    handle = undefined;
    render();
  }
  method.onchange = () => {
    token.value = "";
    message.textContent = "";
    reset();
  };
  cancel.onclick = () => {
    reset();
    message.textContent = "Sign-in cancelled.";
    submit.focus();
  };
  return {
    open(profile?: { browser?: boolean; signed_out?: boolean }) {
      existing = !!profile && !profile.signed_out;
      locked = !!profile?.browser && existing;
      method.value = profile?.browser ? "browser" : "token";
      reset();
    },
    reset,
    render,
    browser: () => method.value === "browser",
    waiting: () => !!handle,
    receive(target: string, value: string) {
      if (!handle || target !== handle || !/^[a-f0-9]{32}$/.test(value))
        return false;
      code.value = value;
      return true;
    },
    async start(workspace?: string) {
      message.textContent = "Opening the system browser…";
      const version = ++generation;
      const value = await invoke<string>("workspace_sign_in_start", {
        workspace,
        name: name.value.trim(),
        endpoint: endpoint.value.trim(),
      });
      if (version !== generation) return cancelHandle(value);
      handle = value;
      message.textContent = "";
      timeout = window.setTimeout(() => {
        if (version !== generation || !handle) return;
        reset();
        message.textContent = "Sign-in expired. Start a new sign-in.";
      }, 300000);
    },
    focus() {
      if (handle) code.focus();
    },
    finish<T>() {
      window.clearTimeout(timeout);
      const args = { handle, code: code.value.trim() };
      code.value = "";
      handle = undefined;
      return invoke<T>("workspace_sign_in_finish", args);
    },
  };
}
