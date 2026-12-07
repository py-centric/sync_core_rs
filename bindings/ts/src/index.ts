import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

export interface HlcTimestamp {
  physical_ms: number;
  logical: number;
  node_id: string;
}

export interface LwwRegister<T> {
  value: T;
  timestamp: HlcTimestamp;
}

export interface SerializedOrSet {
  adds: Record<string, string[]>;
  removes: string[];
}

export interface SerializedSyncDocument {
  doc_id: string;
  map: {
    entries: Record<string, LwwRegister<unknown | null>>;
  };
  sets: Record<string, SerializedOrSet>;
}

export interface VaultSnapshot {
  format_version: number;
  exported_at_ms: number;
  doc_id: string;
  document: SerializedSyncDocument;
  state_digest: string;
  checksum_sha256: string;
}

export function compareHlc(a: HlcTimestamp, b: HlcTimestamp): number {
  if (a.physical_ms !== b.physical_ms) {
    return a.physical_ms < b.physical_ms ? -1 : 1;
  }
  if (a.logical !== b.logical) {
    return a.logical < b.logical ? -1 : 1;
  }
  if (a.node_id !== b.node_id) {
    return a.node_id < b.node_id ? -1 : 1;
  }
  return 0;
}

export function hlcToDotTag(ts: HlcTimestamp): string {
  return `${ts.node_id}:${ts.physical_ms}:${ts.logical}`;
}

export class HlcClock {
  private lastPhysicalMs = 0;
  private lastLogical = 0;

  constructor(public readonly nodeId: string) {
    if (!nodeId.trim()) {
      throw new Error("nodeId must not be empty");
    }
  }

  tick(nowMs: number): HlcTimestamp {
    if (nowMs > this.lastPhysicalMs) {
      this.lastPhysicalMs = nowMs;
      this.lastLogical = 0;
    } else {
      this.lastLogical += 1;
    }
    return {
      physical_ms: this.lastPhysicalMs,
      logical: this.lastLogical,
      node_id: this.nodeId,
    };
  }

  receive(remote: HlcTimestamp, nowMs: number): HlcTimestamp {
    const maxPhys = Math.max(nowMs, this.lastPhysicalMs, remote.physical_ms);
    if (maxPhys === this.lastPhysicalMs && maxPhys === remote.physical_ms) {
      this.lastLogical = Math.max(this.lastLogical, remote.logical) + 1;
    } else if (maxPhys === this.lastPhysicalMs) {
      this.lastLogical += 1;
    } else if (maxPhys === remote.physical_ms) {
      this.lastLogical = remote.logical + 1;
    } else {
      this.lastLogical = 0;
    }
    this.lastPhysicalMs = maxPhys;
    return {
      physical_ms: this.lastPhysicalMs,
      logical: this.lastLogical,
      node_id: this.nodeId,
    };
  }
}

function canonicalStringify(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((v) => canonicalStringify(v)).join(",")}]`;
  }
  const obj = value as Record<string, unknown>;
  const keys = Object.keys(obj).sort();
  return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalStringify(obj[k])}`).join(",")}}`;
}

export function sha256Hex(input: string): string {
  return createHash("sha256").update(input, "utf8").digest("hex");
}

function shouldReplaceRegister(
  current: LwwRegister<unknown | null>,
  candidate: LwwRegister<unknown | null>,
): boolean {
  const cmp = compareHlc(candidate.timestamp, current.timestamp);
  if (cmp > 0) return true;
  if (cmp < 0) return false;
  const curJson = canonicalStringify(current.value);
  const candJson = canonicalStringify(candidate.value);
  return candJson > curJson;
}

export class PureSyncDocument {
  private readonly entries = new Map<string, LwwRegister<unknown | null>>();
  private readonly sets = new Map<
    string,
    { adds: Map<string, Set<string>>; removes: Set<string> }
  >();

  constructor(public readonly docId: string) {}

  mapSet(key: string, value: unknown, timestamp: HlcTimestamp): void {
    const incoming: LwwRegister<unknown | null> = { value, timestamp };
    const existing = this.entries.get(key);
    if (!existing || shouldReplaceRegister(existing, incoming)) {
      this.entries.set(key, incoming);
    }
  }

  mapDelete(key: string, timestamp: HlcTimestamp): void {
    const incoming: LwwRegister<unknown | null> = { value: null, timestamp };
    const existing = this.entries.get(key);
    if (!existing || shouldReplaceRegister(existing, incoming)) {
      this.entries.set(key, incoming);
    }
  }

  mapGet(key: string): unknown | undefined {
    const reg = this.entries.get(key);
    if (!reg || reg.value === null) return undefined;
    return reg.value;
  }

  setAdd(setName: string, element: string, dotTag: string): void {
    let set = this.sets.get(setName);
    if (!set) {
      set = { adds: new Map(), removes: new Set() };
      this.sets.set(setName, set);
    }
    let tags = set.adds.get(element);
    if (!tags) {
      tags = new Set();
      set.adds.set(element, tags);
    }
    tags.add(dotTag);
  }

  setRemove(setName: string, element: string): string[] {
    const set = this.sets.get(setName);
    if (!set) return [];
    const tags = set.adds.get(element);
    if (!tags) return [];
    const removed: string[] = [];
    for (const tag of tags) {
      if (!set.removes.has(tag)) {
        set.removes.add(tag);
        removed.push(tag);
      }
    }
    return removed.sort();
  }

  setElements(setName: string): string[] {
    const set = this.sets.get(setName);
    if (!set) return [];
    const out: string[] = [];
    for (const [elem, tags] of set.adds.entries()) {
      for (const tag of tags) {
        if (!set.removes.has(tag)) {
          out.push(elem);
          break;
        }
      }
    }
    return out.sort();
  }

  merge(other: PureSyncDocument): void {
    if (other.docId !== this.docId) {
      throw new Error(`document id mismatch: expected ${this.docId}, actual ${other.docId}`);
    }
    for (const [k, reg] of other.entries.entries()) {
      const existing = this.entries.get(k);
      if (!existing || shouldReplaceRegister(existing, reg)) {
        this.entries.set(k, {
          value: reg.value,
          timestamp: { ...reg.timestamp },
        });
      }
    }
    for (const [name, otherSet] of other.sets.entries()) {
      let local = this.sets.get(name);
      if (!local) {
        local = { adds: new Map(), removes: new Set() };
        this.sets.set(name, local);
      }
      for (const [elem, tags] of otherSet.adds.entries()) {
        let localTags = local.adds.get(elem);
        if (!localTags) {
          localTags = new Set();
          local.adds.set(elem, localTags);
        }
        for (const t of tags) localTags.add(t);
      }
      for (const r of otherSet.removes) local.removes.add(r);
    }
  }

  toJSON(): SerializedSyncDocument {
    const sortedMap: Record<string, LwwRegister<unknown | null>> = {};
    for (const k of Array.from(this.entries.keys()).sort()) {
      const reg = this.entries.get(k)!;
      sortedMap[k] = {
        value: reg.value,
        timestamp: { ...reg.timestamp },
      };
    }
    const sortedSets: Record<string, SerializedOrSet> = {};
    for (const name of Array.from(this.sets.keys()).sort()) {
      const s = this.sets.get(name)!;
      const adds: Record<string, string[]> = {};
      for (const elem of Array.from(s.adds.keys()).sort()) {
        adds[elem] = Array.from(s.adds.get(elem)!).sort();
      }
      sortedSets[name] = {
        adds,
        removes: Array.from(s.removes).sort(),
      };
    }
    return {
      doc_id: this.docId,
      map: { entries: sortedMap },
      sets: sortedSets,
    };
  }

  static fromJSON(raw: SerializedSyncDocument): PureSyncDocument {
    const doc = new PureSyncDocument(raw.doc_id);
    for (const [k, reg] of Object.entries(raw.map.entries)) {
      doc.entries.set(k, {
        value: reg.value,
        timestamp: { ...reg.timestamp },
      });
    }
    for (const [name, s] of Object.entries(raw.sets)) {
      const adds = new Map<string, Set<string>>();
      for (const [elem, tags] of Object.entries(s.adds)) {
        adds.set(elem, new Set(tags));
      }
      doc.sets.set(name, { adds, removes: new Set(s.removes) });
    }
    return doc;
  }

  stateDigest(): string {
    return sha256Hex(canonicalStringify(this.toJSON()));
  }

  exportVaultSnapshot(exportedAtMs: number): string {
    const document = this.toJSON();
    const state_digest = this.stateDigest();
    const payload = {
      format_version: 1,
      exported_at_ms: exportedAtMs,
      doc_id: this.docId,
      document,
      state_digest,
    };
    const checksum_sha256 = sha256Hex(canonicalStringify(payload));
    const snapshot: VaultSnapshot = {
      ...payload,
      checksum_sha256,
    };
    return JSON.stringify(snapshot);
  }

  static importVaultSnapshot(snapshotJson: string): VaultSnapshot {
    const parsed = JSON.parse(snapshotJson) as VaultSnapshot;
    if (parsed.format_version !== 1) {
      throw new Error(`unsupported snapshot format version: ${parsed.format_version}`);
    }
    const doc = PureSyncDocument.fromJSON(parsed.document);
    const actualStateDigest = doc.stateDigest();
    if (actualStateDigest !== parsed.state_digest) {
      throw new Error(
        `checksum mismatch: expected ${parsed.state_digest}, actual ${actualStateDigest}`,
      );
    }
    const payload = {
      format_version: parsed.format_version,
      exported_at_ms: parsed.exported_at_ms,
      doc_id: parsed.doc_id,
      document: parsed.document,
      state_digest: parsed.state_digest,
    };
    const actualChecksum = sha256Hex(canonicalStringify(payload));
    if (actualChecksum !== parsed.checksum_sha256) {
      throw new Error(
        `checksum mismatch: expected ${parsed.checksum_sha256}, actual ${actualChecksum}`,
      );
    }
    return parsed;
  }
}

interface FfiEnvelope<T = Record<string, unknown>> {
  ok: boolean;
  data?: T;
  error?: string;
}

export function resolveDefaultLibraryPath(): string | null {
  const fromEnv = process.env.SYNC_CORE_LIB_PATH;
  if (fromEnv && existsSync(fromEnv)) return fromEnv;

  const candidates = [
    resolve(import.meta.dir, "../../../target/release/libsync_core_ffi.so"),
    resolve(import.meta.dir, "../../../target/debug/libsync_core_ffi.so"),
    resolve(import.meta.dir, "../../../target/release/libsync_core_ffi.dylib"),
  ];
  for (const c of candidates) {
    if (existsSync(c)) return c;
  }
  return null;
}

/**
 * Native C-ABI wrapper powered by `bun:ffi` and `libsync_core_ffi`.
 */
export class NativeSyncEngine {
  private readonly lib: ReturnType<typeof import("bun:ffi").dlopen>;
  private readonly CStringCtor: typeof import("bun:ffi").CString;
  private handle: unknown;

  private constructor(
    lib: ReturnType<typeof import("bun:ffi").dlopen>,
    CStringCtor: typeof import("bun:ffi").CString,
    handle: unknown,
  ) {
    this.lib = lib;
    this.CStringCtor = CStringCtor;
    this.handle = handle;
  }

  static async create(nodeId: string, docId: string, libPath?: string): Promise<NativeSyncEngine> {
    const resolved = libPath ?? resolveDefaultLibraryPath();
    if (!resolved) {
      throw new Error("libsync_core_ffi shared library not found");
    }
    const ffi = await import("bun:ffi");
    const lib = ffi.dlopen(resolved, {
      sync_core_version: { args: [], returns: ffi.FFIType.cstring },
      sync_engine_new: {
        args: [ffi.FFIType.cstring, ffi.FFIType.cstring],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_free: { args: [ffi.FFIType.ptr], returns: ffi.FFIType.void },
      sync_string_free: { args: [ffi.FFIType.ptr], returns: ffi.FFIType.void },
      sync_engine_map_set: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring, ffi.FFIType.cstring, ffi.FFIType.u64],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_map_delete: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring, ffi.FFIType.u64],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_set_add: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring, ffi.FFIType.cstring, ffi.FFIType.u64],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_set_remove: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring, ffi.FFIType.cstring],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_export_state_json: {
        args: [ffi.FFIType.ptr],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_merge_state_json: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_export_vault_snapshot: {
        args: [ffi.FFIType.ptr, ffi.FFIType.u64],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_import_vault_snapshot: {
        args: [ffi.FFIType.ptr, ffi.FFIType.cstring],
        returns: ffi.FFIType.ptr,
      },
      sync_engine_state_digest: {
        args: [ffi.FFIType.ptr],
        returns: ffi.FFIType.ptr,
      },
    });

    const handle = lib.symbols.sync_engine_new(
      Buffer.from(`${nodeId}\0`, "utf8"),
      Buffer.from(`${docId}\0`, "utf8"),
    );
    if (!handle) {
      lib.close();
      throw new Error("sync_engine_new returned null handle");
    }
    return new NativeSyncEngine(lib, ffi.CString, handle);
  }

  private consumeEnvelope<T = Record<string, unknown>>(ptr: unknown): T {
    if (!ptr) {
      throw new Error("FFI call returned null pointer");
    }
    const text = new this.CStringCtor(ptr as never).toString();
    (this.lib.symbols.sync_string_free as (p: unknown) => void)(ptr);
    const parsed = JSON.parse(text) as FfiEnvelope<T>;
    if (!parsed.ok) {
      throw new Error(parsed.error ?? "unknown sync-core FFI error");
    }
    return parsed.data as T;
  }

  mapSet(key: string, value: unknown, nowMs: number): { hlc: HlcTimestamp; digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_map_set as (
        h: unknown,
        k: Buffer,
        v: Buffer,
        t: bigint,
      ) => unknown
    )(
      this.handle,
      Buffer.from(`${key}\0`, "utf8"),
      Buffer.from(`${JSON.stringify(value)}\0`, "utf8"),
      BigInt(nowMs),
    );
    return this.consumeEnvelope(ptr);
  }

  mapDelete(key: string, nowMs: number): { hlc: HlcTimestamp; digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_map_delete as (h: unknown, k: Buffer, t: bigint) => unknown
    )(this.handle, Buffer.from(`${key}\0`, "utf8"), BigInt(nowMs));
    return this.consumeEnvelope(ptr);
  }

  setAdd(setName: string, element: string, nowMs: number): { dot_tag: string; digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_set_add as (
        h: unknown,
        s: Buffer,
        e: Buffer,
        t: bigint,
      ) => unknown
    )(
      this.handle,
      Buffer.from(`${setName}\0`, "utf8"),
      Buffer.from(`${element}\0`, "utf8"),
      BigInt(nowMs),
    );
    return this.consumeEnvelope(ptr);
  }

  setRemove(setName: string, element: string): { removed_tags: string[]; digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_set_remove as (h: unknown, s: Buffer, e: Buffer) => unknown
    )(
      this.handle,
      Buffer.from(`${setName}\0`, "utf8"),
      Buffer.from(`${element}\0`, "utf8"),
    );
    return this.consumeEnvelope(ptr);
  }

  exportStateJson(): string {
    const ptr = (this.lib.symbols.sync_engine_export_state_json as (h: unknown) => unknown)(
      this.handle,
    );
    const data = this.consumeEnvelope(ptr);
    return JSON.stringify(data);
  }

  mergeStateJson(remoteStateJson: string): { digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_merge_state_json as (h: unknown, s: Buffer) => unknown
    )(this.handle, Buffer.from(`${remoteStateJson}\0`, "utf8"));
    return this.consumeEnvelope(ptr);
  }

  exportVaultSnapshot(nowMs: number): string {
    const ptr = (
      this.lib.symbols.sync_engine_export_vault_snapshot as (h: unknown, t: bigint) => unknown
    )(this.handle, BigInt(nowMs));
    const data = this.consumeEnvelope<{ snapshot_json: string }>(ptr);
    return data.snapshot_json;
  }

  importVaultSnapshot(snapshotJson: string): { imported_checksum: string; digest: string } {
    const ptr = (
      this.lib.symbols.sync_engine_import_vault_snapshot as (h: unknown, s: Buffer) => unknown
    )(this.handle, Buffer.from(`${snapshotJson}\0`, "utf8"));
    return this.consumeEnvelope(ptr);
  }

  stateDigest(): string {
    const ptr = (this.lib.symbols.sync_engine_state_digest as (h: unknown) => unknown)(this.handle);
    const data = this.consumeEnvelope<{ digest: string }>(ptr);
    return data.digest;
  }

  close(): void {
    if (this.handle) {
      (this.lib.symbols.sync_engine_free as (h: unknown) => void)(this.handle);
      this.handle = null;
      this.lib.close();
    }
  }
}
