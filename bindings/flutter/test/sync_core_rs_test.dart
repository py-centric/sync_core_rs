import 'package:sync_core_rs/sync_core_rs.dart';
import 'package:test/test.dart';

void main() {
  group('PureDartSyncEngine (pure-Dart fallback)', () {
    test('sha256Hex matches standard NIST vector', () {
      expect(
        sha256Hex('abc'),
        equals('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'),
      );
    });

    test('LWW-Map and OR-Set merge commutatively and verify vault snapshots', () {
      final a = PureDartSyncEngine(nodeId: 'dart-a', docId: 'doc-dart');
      final b = PureDartSyncEngine(nodeId: 'dart-b', docId: 'doc-dart');

      a.mapSet('mode', 'offline', 1000);
      b.mapSet('mode', 'synced', 1005);
      a.setAdd('tags', 'flutter', 1010);
      b.setAdd('tags', 'crdt', 1012);

      final snapA = a.exportVaultSnapshot(1020);
      b.importVaultSnapshot(snapA);
      a.mergeStateJson(b.exportStateJson());

      expect(a.stateDigest(), equals(b.stateDigest()));
      expect(a.mapGet('mode'), equals('synced'));
      expect(a.setElements('tags'), equals(['crdt', 'flutter']));

      final tampered = snapA.replaceFirst('offline', 'tampered');
      expect(() => b.importVaultSnapshot(tampered), throwsStateError);
    });
  });

  group('NativeSyncEngine (dart:ffi -> libsync_core_ffi)', () {
    test('merges vault snapshots across native FFI handles', () {
      final libPath = resolveNativeLibraryPath();
      expect(libPath, isNotNull);

      final a = NativeSyncEngine.open(
        nodeId: 'ffi-dart-a',
        docId: 'doc-ffi',
        libraryPath: libPath,
      );
      final b = NativeSyncEngine.open(
        nodeId: 'ffi-dart-b',
        docId: 'doc-ffi',
        libraryPath: libPath,
      );
      try {
        a.mapSet('title', 'Field Sync', 3000);
        a.setAdd('tags', 'native', 3001);
        final snapA = a.exportVaultSnapshot(3002);
        b.importVaultSnapshot(snapA);

        expect(a.stateDigest(), equals(b.stateDigest()));

        final badSnap = snapA.replaceFirst('Field Sync', 'Corrupted');
        expect(() => b.importVaultSnapshot(badSnap), throwsStateError);
      } finally {
        a.close();
        b.close();
      }
    });
  });
}
