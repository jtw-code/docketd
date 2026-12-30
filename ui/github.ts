// Bare owner/repo is the shorthand used by docketed. Only expand that form
// or a recognized GitHub clone URL, never an arbitrary remote.
export function githubRepository(value: string) {
  const match =
    /^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)?([a-z0-9-]{1,39})\/([\w.-]+)\/?$/i.exec(
      value,
    );
  if (!match) return;
  const [, owner, name] = match;
  const repo = name.replace(/\.git$/i, "");
  if (/^-|-$|--/.test(owner) || !/[\w-]/.test(repo) || repo.length > 100)
    return;
  return "https://github.com/" + owner + "/" + repo;
}

export function githubBranch(repo?: string, branch?: string) {
  if (
    !repo ||
    !branch ||
    /^-|[.\s]$|[\x00-\x20\x7f~^:?*\[\\]|\.\.|@\{/.test(branch)
  )
    return;
  const parts = branch.split("/");
  if (parts.some((p) => !p || p.startsWith(".") || p.endsWith(".lock"))) return;
  return repo + "/tree/" + parts.map(encodeURIComponent).join("/");
}
