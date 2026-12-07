import { describe, expect, test } from "bun:test";
import {
  HlcClock,
  NativeSyncEngine,
  PureSyncDocument,
  hlcToDotTag,
  resolveDefaultLibraryPath,
} from "../src/index";

describe("PureSyncDocument (zero-network TypeScript CRDT)", () => {
  test("LWW-Map and OR-Set converge commutatively and idempotently", () => {
    const clockA = new HlcClock("ts-node-a");
    const clockB = new HlcClock("ts-node-b");

    const a = new PureSyncDocument("doc-1");
    const b = new PureSyncDocument("doc-1");

    const t1 = clockA.tick(1000);
    const t2 = clockB.tick(1005);
    a.mapSet("status", "offline", t1);
    b.mapSet("status", "synced", t2);

    a.setAdd("tags", "field", hlcToDotTag(clockA.tick(1010)));
    b.setAdd("tags", "vault", hlcToDotTag(clockB.tick(1011)));

    const ab = PureSyncDocument.fromJSON(a.toJSON());
    ab.merge(b);

    const ba = PureSyncDocument.fromJSON(b.toJSON());
    ba.merge(a);

    expect(ab.stateDigest()).toBe(ba.stateDigest());
    expect(ab.mapGet("status")).toBe("synced");
    expect(ab.setElements("tags")).toEqual(["field", "vault"]);

    // Idempotency
    const before = ab.stateDigest();
    ab.merge(ab);
    expect(ab.stateDigest()).toBe(before);
  });

  test("Vault snapshot export/import verifies SHA-256 and rejects tampering", () => {
    const clock = new HlcClock("vault-ts");
    const doc = new PureSyncDocument("vault-01");
    doc.mapSet("mode", "connect-src-none", clock.tick(2000));

    const snap = doc.exportVaultSnapshot(2005);
    const imported = PureSyncDocument.importVaultSnapshot(snap);
    expect(imported.state_digest).toBe(doc.stateDigest());

    const tampered = snap.replace("connect-src-none", "tampered-mode");
    expect(() => PureSyncDocument.importVaultSnapshot(tampered)).toThrow("checksum mismatch");
  });
});

describe("NativeSyncEngine (bun:ffi -> libsync_core_ffi)", () => {
  test("merges states and verifies vault snapshots across native handles", async () => {
    const libPath = resolveDefaultLibraryPath();
    expect(libPath).not.toBeNull();

    const engA = await NativeSyncEngine.create("bun-a", "shared-doc", libPath!);
    const engB = await NativeSyncEngine.create("bun-b", "shared-doc", libPath!);
    try {
      engA.mapSet("title", "Offline Ledger", 5000);
      engA.setAdd("labels", "foss", 5001);
      engB.mapSet("region", "za-cpt", 5002);

      const snapA = engA.exportVaultSnapshot(5003);
      engB.importVaultSnapshot(snapA);

      const stateB = engB.exportStateJson();
      engA.mergeStateJson(stateB);

      expect(engA.stateDigest()).toBe(engB.stateDigest());

      // Tampered snapshot must throw
      const badSnap = snapA.replace("Offline Ledger", "Corrupted Ledger");
      expect(() => engB.importVaultSnapshot(badSnap)).toThrow();
    } finally {
      engA.close();
      engB.close();
    }
  });
});
