/**
 * CW-RUST-M02 — keep Rust's `superadmin` permission catalog identical to upstream.
 *
 *   bun run verify:m02-superadmin --source <upstream checkout>            # check (exit 1 on drift)
 *   bun run verify:m02-superadmin --source <upstream checkout> --write    # regenerate
 *
 * Bun answers the platform-owned `superadmin` role from the code catalog, never from stored `role_permission` rows
 * (`packages/auth/src/rbac/superadmin-permissions.ts`, ADR-0112, migration 1501). Rust ports the LOGIC
 * (`answers_from_catalog`, `effective_permission_keys` in `rust/crates/cw-authz`) and reads the DATA from
 * `rust/crates/cw-authz/superadmin_catalog.json`. This script asks upstream's real `effectivePermissionKeys` for that
 * key list, so the file is exactly what Bun grants, and compares it with the stored file. It also pins a SHA-256 of
 * `superadmin-permissions.ts` and `platform-reserved.ts`: a logic edit the data comparison cannot see fails the check
 * until a human re-reviews the port.
 *
 * The source must contain migration 1501 (upstream main from the superadmin change onward). It is NOT the
 * `verification/config.json` M00 pin (`9e0899a`), which predates `superadmin`; that pin still governs
 * `verify:m02-reserved` and the test inventory, and is deliberately left alone. `generatedFrom.commit` records the
 * source checkout's own HEAD and is informational: the check compares everything else.
 */
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const flag = (name: string) => { const i = process.argv.indexOf(name); return i >= 0 ? process.argv[i + 1] : undefined; };
const root = resolve(import.meta.dir, "../..");
const target = join(root, "rust/crates/cw-authz/superadmin_catalog.json");
const reservedTarget = join(root, "rust/crates/cw-authz/reserved_platform_roles.json");

const PINNED_FILES = [
  "packages/auth/src/rbac/superadmin-permissions.ts",
  "packages/auth/src/roles/platform-reserved.ts",
] as const;

const sha256 = (path: string) => createHash("sha256").update(readFileSync(path)).digest("hex");
const sorted = (keys: Iterable<string>) => [...keys].sort();

export async function generate(source: string) {
  const superadmin = await import(join(source, "packages/auth/src/rbac/superadmin-permissions.ts"));
  const reserved = await import(join(source, "packages/auth/src/roles/platform-reserved.ts"));
  const materialization = await import(join(source, "packages/auth/src/roles/template-materialization.ts"));
  const roleKey = reserved.SUPERADMIN_ROLE_KEY as string;
  const permissionKeys = sorted(superadmin.effectivePermissionKeys(roleKey, [], null) as readonly string[]);
  const excludedKeys = sorted(materialization.FULL_CATALOG_EXCLUDED_KEYS as ReadonlySet<string>);
  const overlap = excludedKeys.filter((k) => permissionKeys.includes(k));
  if (overlap.length > 0) throw Error(`superadmin catalog contains withheld keys: ${overlap.join(", ")}`);
  if (new Set(permissionKeys).size !== permissionKeys.length) throw Error("superadmin catalog has duplicate keys");
  return {
    generatedFrom: {
      repository: "Engrace-Hospice/chartwarden",
      commit: execFileSync("git", ["-C", source, "rev-parse", "HEAD"], { encoding: "utf8" }).trim(),
      files: Object.fromEntries(PINNED_FILES.map((f) => [f, sha256(join(source, f))])),
    },
    superadminRoleKey: roleKey,
    reservedKeys: sorted(reserved.RESERVED_PLATFORM_ROLE_KEYS as readonly string[]),
    excludedKeys,
    permissionKeys,
  };
}

/** Rust's reserved set is `reserved_platform_roles.json` plus `superadminRoleKey`; it must equal upstream's. */
function reservedDrift(fresh: Awaited<ReturnType<typeof generate>>): string | undefined {
  const stored = JSON.parse(readFileSync(reservedTarget, "utf8")).reservedKeys as string[];
  const rust = sorted(new Set([...stored, fresh.superadminRoleKey]));
  return JSON.stringify(rust) === JSON.stringify(fresh.reservedKeys)
    ? undefined
    : `Rust reserves ${JSON.stringify(rust)} but upstream reserves ${JSON.stringify(fresh.reservedKeys)}`;
}

async function main() {
  const source = flag("--source");
  if (!source) throw Error("Usage: verify:m02-superadmin --source <upstream checkout> [--write]");
  const fresh = await generate(resolve(source));
  const drift = reservedDrift(fresh);
  if (drift) {
    console.error(`reserved role keys differ: ${drift}. Re-review cw-authz is_reserved_platform_role_key.`);
    process.exitCode = 1;
    return;
  }
  if (process.argv.includes("--write")) {
    writeFileSync(target, JSON.stringify(fresh, null, 2) + "\n");
    console.log(`wrote ${target} (${fresh.permissionKeys.length} keys from ${fresh.generatedFrom.commit.slice(0, 7)})`);
    return;
  }
  const stored = JSON.parse(readFileSync(target, "utf8"));
  const comparable = { ...fresh, generatedFrom: { ...fresh.generatedFrom, commit: stored.generatedFrom?.commit } };
  if (JSON.stringify(stored) !== JSON.stringify(comparable)) {
    console.error("superadmin_catalog.json differs from upstream. Re-review the Rust port of superadmin-permissions.ts, then --write.");
    process.exitCode = 1;
    return;
  }
  console.log(`superadmin_catalog.json matches upstream (${fresh.permissionKeys.length} keys)`);
}
if (import.meta.main) await main();
