library sync_core_rs;

import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

/// Hybrid Logical Clock timestamp with deterministic total ordering.
class HlcTimestamp implements Comparable<HlcTimestamp> {
  final int physicalMs;
  final int logical;
  final String nodeId;

  const HlcTimestamp({
    required this.physicalMs,
    required this.logical,
    required this.nodeId,
  });

  String toDotTag() => '$nodeId:$physicalMs:$logical';

  Map<String, Object?> toJson() => {
        'physical_ms': physicalMs,
        'logical': logical,
        'node_id': nodeId,
      };

  factory HlcTimestamp.fromJson(Map<String, Object?> json) {
    return HlcTimestamp(
      physicalMs: (json['physical_ms'] as num).toInt(),
      logical: (json['logical'] as num).toInt(),
      nodeId: json['node_id'] as String,
    );
  }

  @override
  int compareTo(HlcTimestamp other) {
    final p = physicalMs.compareTo(other.physicalMs);
    if (p != 0) return p;
    final l = logical.compareTo(other.logical);
    if (l != 0) return l;
    return nodeId.compareTo(other.nodeId);
  }

  @override
  bool operator ==(Object other) =>
      other is HlcTimestamp &&
      physicalMs == other.physicalMs &&
      logical == other.logical &&
      nodeId == other.nodeId;

  @override
  int get hashCode => Object.hash(physicalMs, logical, nodeId);
}

/// Monotonic Hybrid Logical Clock generator.
class HlcClock {
  final String nodeId;
  int _lastPhysicalMs = 0;
  int _lastLogical = 0;

  HlcClock(this.nodeId) {
    if (nodeId.trim().isEmpty) {
      throw ArgumentError('nodeId must not be empty');
    }
  }

  HlcTimestamp tick(int nowMs) {
    if (nowMs > _lastPhysicalMs) {
      _lastPhysicalMs = nowMs;
      _lastLogical = 0;
    } else {
      _lastLogical += 1;
    }
    return HlcTimestamp(
      physicalMs: _lastPhysicalMs,
      logical: _lastLogical,
      nodeId: nodeId,
    );
  }
}

/// Deterministic FIPS 180-4 SHA-256 hex digest (zero external dependencies).
String sha256Hex(String input) {
  final bytes = utf8.encode(input);
  const k = <int>[
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
    0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ];

  int h0 = 0x6a09e667;
  int h1 = 0xbb67ae85;
  int h2 = 0x3c6ef372;
  int h3 = 0xa54ff53a;
  int h4 = 0x510e527f;
  int h5 = 0x9b05688c;
  int h6 = 0x1f83d9ab;
  int h7 = 0x5be0cd19;

  final bitLen = bytes.length * 8;
  final paddedLen = ((bytes.length + 9 + 63) ~/ 64) * 64;
  final padded = Uint8List(paddedLen);
  padded.setRange(0, bytes.length, bytes);
  padded[bytes.length] = 0x80;
  final bd = ByteData.sublistView(padded);
  bd.setUint32(paddedLen - 8, (bitLen ~/ 0x100000000) & 0xffffffff, Endian.big);
  bd.setUint32(paddedLen - 4, bitLen & 0xffffffff, Endian.big);

  int rotr(int x, int n) => ((x >>> n) | (x << (32 - n))) & 0xffffffff;

  final w = Uint32List(64);
  for (int offset = 0; offset < paddedLen; offset += 64) {
    for (int i = 0; i < 16; i++) {
      w[i] = bd.getUint32(offset + i * 4, Endian.big);
    }
    for (int i = 16; i < 64; i++) {
      final s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      final s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) & 0xffffffff;
    }

    int a = h0, b = h1, c = h2, d = h3, e = h4, f = h5, g = h6, h = h7;
    for (int i = 0; i < 64; i++) {
      final s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      final ch = (e & f) ^ ((~e & 0xffffffff) & g);
      final temp1 = (h + s1 + ch + k[i] + w[i]) & 0xffffffff;
      final s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      final maj = (a & b) ^ (a & c) ^ (b & c);
      final temp2 = (s0 + maj) & 0xffffffff;

      h = g;
      g = f;
      f = e;
      e = (d + temp1) & 0xffffffff;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) & 0xffffffff;
    }

    h0 = (h0 + a) & 0xffffffff;
    h1 = (h1 + b) & 0xffffffff;
    h2 = (h2 + c) & 0xffffffff;
    h3 = (h3 + d) & 0xffffffff;
    h4 = (h4 + e) & 0xffffffff;
    h5 = (h5 + f) & 0xffffffff;
    h6 = (h6 + g) & 0xffffffff;
    h7 = (h7 + h) & 0xffffffff;
  }

  String hex32(int v) => v.toRadixString(16).padLeft(8, '0');
  return '${hex32(h0)}${hex32(h1)}${hex32(h2)}${hex32(h3)}'
      '${hex32(h4)}${hex32(h5)}${hex32(h6)}${hex32(h7)}';
}

String _canonicalJson(Object? value) {
  if (value == null || value is num || value is bool || value is String) {
    return jsonEncode(value);
  }
  if (value is List) {
    return '[${value.map(_canonicalJson).join(',')}]';
  }
  if (value is Map) {
    final keys = value.keys.map((k) => k.toString()).toList()..sort();
    final parts = keys.map((k) => '${jsonEncode(k)}:${_canonicalJson(value[k])}');
    return '{${parts.join(',')}}';
  }
  return jsonEncode(value);
}

class _LwwReg {
  Object? value;
  HlcTimestamp timestamp;
  _LwwReg(this.value, this.timestamp);

  bool shouldReplace(_LwwReg candidate) {
    final cmp = candidate.timestamp.compareTo(timestamp);
    if (cmp > 0) return true;
    if (cmp < 0) return false;
    return _canonicalJson(candidate.value).compareTo(_canonicalJson(value)) > 0;
  }

  Map<String, Object?> toJson() => {
        'value': value,
        'timestamp': timestamp.toJson(),
      };
}

/// Pure-Dart fallback CRDT engine (zero native dependencies, works offline/Web).
class PureDartSyncEngine {
  final String docId;
  final HlcClock clock;
  final Map<String, _LwwReg> _entries = {};
  final Map<String, Map<String, Set<String>>> _setAdds = {};
  final Map<String, Set<String>> _setRemoves = {};

  PureDartSyncEngine({required String nodeId, required this.docId})
      : clock = HlcClock(nodeId);

  String mapSet(String key, Object? value, int nowMs) {
    final ts = clock.tick(nowMs);
    final incoming = _LwwReg(value, ts);
    final existing = _entries[key];
    if (existing == null || existing.shouldReplace(incoming)) {
      _entries[key] = incoming;
    }
    return stateDigest();
  }

  String mapDelete(String key, int nowMs) {
    final ts = clock.tick(nowMs);
    final incoming = _LwwReg(null, ts);
    final existing = _entries[key];
    if (existing == null || existing.shouldReplace(incoming)) {
      _entries[key] = incoming;
    }
    return stateDigest();
  }

  Object? mapGet(String key) => _entries[key]?.value;

  String setAdd(String setName, String element, int nowMs) {
    final ts = clock.tick(nowMs);
    final adds = _setAdds.putIfAbsent(setName, () => {});
    adds.putIfAbsent(element, () => {}).add(ts.toDotTag());
    _setRemoves.putIfAbsent(setName, () => {});
    return stateDigest();
  }

  List<String> setRemove(String setName, String element) {
    final adds = _setAdds[setName]?[element];
    if (adds == null) return const [];
    final removes = _setRemoves.putIfAbsent(setName, () => {});
    final removed = <String>[];
    for (final tag in adds) {
      if (removes.add(tag)) removed.add(tag);
    }
    removed.sort();
    return removed;
  }

  List<String> setElements(String setName) {
    final adds = _setAdds[setName];
    if (adds == null) return const [];
    final removes = _setRemoves[setName] ?? const <String>{};
    final result = <String>[];
    for (final entry in adds.entries) {
      if (entry.value.any((tag) => !removes.contains(tag))) {
        result.add(entry.key);
      }
    }
    result.sort();
    return result;
  }

  Map<String, Object?> exportState() {
    final mapKeys = _entries.keys.toList()..sort();
    final mapEntries = <String, Object?>{};
    for (final k in mapKeys) {
      mapEntries[k] = _entries[k]!.toJson();
    }

    final setNames = <String>{..._setAdds.keys, ..._setRemoves.keys}.toList()
      ..sort();
    final setsOut = <String, Object?>{};
    for (final name in setNames) {
      final addsMap = _setAdds[name] ?? const {};
      final elemKeys = addsMap.keys.toList()..sort();
      final addsJson = <String, Object?>{};
      for (final elem in elemKeys) {
        final tags = addsMap[elem]!.toList()..sort();
        addsJson[elem] = tags;
      }
      final removes = (_setRemoves[name] ?? const <String>{}).toList()..sort();
      setsOut[name] = {'adds': addsJson, 'removes': removes};
    }

    return {
      'doc_id': docId,
      'map': {'entries': mapEntries},
      'sets': setsOut,
    };
  }

  String exportStateJson() => jsonEncode(exportState());

  String mergeStateJson(String remoteStateJson) {
    final remote = jsonDecode(remoteStateJson) as Map<String, Object?>;
    final remoteDocId = remote['doc_id'] as String;
    if (remoteDocId != docId) {
      throw StateError('document id mismatch: expected $docId, actual $remoteDocId');
    }

    final mapObj = remote['map'] as Map<String, Object?>;
    final entries = mapObj['entries'] as Map<String, Object?>;
    for (final e in entries.entries) {
      final regMap = e.value as Map<String, Object?>;
      final incoming = _LwwReg(
        regMap['value'],
        HlcTimestamp.fromJson(regMap['timestamp'] as Map<String, Object?>),
      );
      final existing = _entries[e.key];
      if (existing == null || existing.shouldReplace(incoming)) {
        _entries[e.key] = incoming;
      }
    }

    final setsObj = remote['sets'] as Map<String, Object?>;
    for (final s in setsObj.entries) {
      final sVal = s.value as Map<String, Object?>;
      final addsIn = sVal['adds'] as Map<String, Object?>;
      final removesIn = (sVal['removes'] as List).cast<String>();
      final localAdds = _setAdds.putIfAbsent(s.key, () => {});
      for (final a in addsIn.entries) {
        final tags = (a.value as List).cast<String>();
        localAdds.putIfAbsent(a.key, () => {}).addAll(tags);
      }
      _setRemoves.putIfAbsent(s.key, () => {}).addAll(removesIn);
    }

    return stateDigest();
  }

  String stateDigest() => sha256Hex(_canonicalJson(exportState()));

  String exportVaultSnapshot(int exportedAtMs) {
    final document = exportState();
    final digest = stateDigest();
    final payload = {
      'format_version': 1,
      'exported_at_ms': exportedAtMs,
      'doc_id': docId,
      'document': document,
      'state_digest': digest,
    };
    final checksum = sha256Hex(_canonicalJson(payload));
    return jsonEncode({...payload, 'checksum_sha256': checksum});
  }

  String importVaultSnapshot(String snapshotJson) {
    final parsed = jsonDecode(snapshotJson) as Map<String, Object?>;
    if (parsed['format_version'] != 1) {
      throw StateError('unsupported snapshot format version');
    }
    final document = parsed['document'] as Map<String, Object?>;
    final expectedDigest = parsed['state_digest'] as String;
    final actualDigest = sha256Hex(_canonicalJson(document));
    if (actualDigest != expectedDigest) {
      throw StateError('checksum mismatch: state_digest');
    }
    final payload = {
      'format_version': parsed['format_version'],
      'exported_at_ms': parsed['exported_at_ms'],
      'doc_id': parsed['doc_id'],
      'document': document,
      'state_digest': expectedDigest,
    };
    final actualChecksum = sha256Hex(_canonicalJson(payload));
    if (actualChecksum != parsed['checksum_sha256']) {
      throw StateError('checksum mismatch: envelope');
    }
    return mergeStateJson(jsonEncode(document));
  }
}

// Low-level libc malloc/free for zero-dependency UTF-8 C string marshaling.
typedef _MallocNative = Pointer<Uint8> Function(IntPtr size);
typedef _MallocDart = Pointer<Uint8> Function(int size);
typedef _FreeNative = Void Function(Pointer<Void> ptr);
typedef _FreeDart = void Function(Pointer<Void> ptr);

final _libc = DynamicLibrary.process();
final _malloc = _libc.lookupFunction<_MallocNative, _MallocDart>('malloc');
final _free = _libc.lookupFunction<_FreeNative, _FreeDart>('free');

Pointer<Uint8> _toCString(String s) {
  final units = utf8.encode(s);
  final ptr = _malloc(units.length + 1);
  final view = ptr.asTypedList(units.length + 1);
  view.setRange(0, units.length, units);
  view[units.length] = 0;
  return ptr;
}

String _fromCString(Pointer<Uint8> ptr) {
  final bytes = <int>[];
  int offset = 0;
  while (true) {
    final b = ptr[offset];
    if (b == 0) break;
    bytes.add(b);
    offset++;
  }
  return utf8.decode(bytes);
}

typedef _EngineNewNative = Pointer<Void> Function(Pointer<Uint8>, Pointer<Uint8>);
typedef _EngineNewDart = Pointer<Void> Function(Pointer<Uint8>, Pointer<Uint8>);
typedef _EngineFreeNative = Void Function(Pointer<Void>);
typedef _EngineFreeDart = void Function(Pointer<Void>);
typedef _StrFreeNative = Void Function(Pointer<Uint8>);
typedef _StrFreeDart = void Function(Pointer<Uint8>);
typedef _MapSetNative = Pointer<Uint8> Function(
    Pointer<Void>, Pointer<Uint8>, Pointer<Uint8>, Uint64);
typedef _MapSetDart = Pointer<Uint8> Function(
    Pointer<Void>, Pointer<Uint8>, Pointer<Uint8>, int);
typedef _SetAddNative = Pointer<Uint8> Function(
    Pointer<Void>, Pointer<Uint8>, Pointer<Uint8>, Uint64);
typedef _SetAddDart = Pointer<Uint8> Function(
    Pointer<Void>, Pointer<Uint8>, Pointer<Uint8>, int);
typedef _ExportSnapNative = Pointer<Uint8> Function(Pointer<Void>, Uint64);
typedef _ExportSnapDart = Pointer<Uint8> Function(Pointer<Void>, int);
typedef _ImportSnapNative = Pointer<Uint8> Function(Pointer<Void>, Pointer<Uint8>);
typedef _ImportSnapDart = Pointer<Uint8> Function(Pointer<Void>, Pointer<Uint8>);
typedef _OneHandleNative = Pointer<Uint8> Function(Pointer<Void>);
typedef _OneHandleDart = Pointer<Uint8> Function(Pointer<Void>);

/// Resolves the compiled `libsync_core_ffi` shared library if present.
String? resolveNativeLibraryPath({String? explicitPath}) {
  if (explicitPath != null && File(explicitPath).existsSync()) {
    return explicitPath;
  }
  final env = Platform.environment['SYNC_CORE_LIB_PATH'];
  if (env != null && File(env).existsSync()) return env;

  final filename = Platform.isMacOS
      ? 'libsync_core_ffi.dylib'
      : Platform.isWindows
          ? 'sync_core_ffi.dll'
          : 'libsync_core_ffi.so';

  final candidates = [
    '../../target/release/$filename',
    '../../target/debug/$filename',
    'target/release/$filename',
    'target/debug/$filename',
  ];
  for (final c in candidates) {
    if (File(c).existsSync()) return File(c).absolute.path;
  }
  return null;
}

/// Native `dart:ffi` engine backed by `libsync_core_ffi`.
class NativeSyncEngine {
  final DynamicLibrary _lib;
  Pointer<Void> _handle;

  late final _EngineFreeDart _engineFree;
  late final _StrFreeDart _stringFree;
  late final _MapSetDart _mapSet;
  late final _SetAddDart _setAdd;
  late final _ExportSnapDart _exportSnap;
  late final _ImportSnapDart _importSnap;
  late final _OneHandleDart _stateDigest;

  NativeSyncEngine._(this._lib, this._handle) {
    _engineFree = _lib.lookupFunction<_EngineFreeNative, _EngineFreeDart>('sync_engine_free');
    _stringFree = _lib.lookupFunction<_StrFreeNative, _StrFreeDart>('sync_string_free');
    _mapSet = _lib.lookupFunction<_MapSetNative, _MapSetDart>('sync_engine_map_set');
    _setAdd = _lib.lookupFunction<_SetAddNative, _SetAddDart>('sync_engine_set_add');
    _exportSnap = _lib.lookupFunction<_ExportSnapNative, _ExportSnapDart>(
        'sync_engine_export_vault_snapshot');
    _importSnap = _lib.lookupFunction<_ImportSnapNative, _ImportSnapDart>(
        'sync_engine_import_vault_snapshot');
    _stateDigest = _lib.lookupFunction<_OneHandleNative, _OneHandleDart>(
        'sync_engine_state_digest');
  }

  factory NativeSyncEngine.open({
    required String nodeId,
    required String docId,
    String? libraryPath,
  }) {
    final resolved = resolveNativeLibraryPath(explicitPath: libraryPath);
    if (resolved == null) {
      throw StateError('libsync_core_ffi shared library not found');
    }
    final lib = DynamicLibrary.open(resolved);
    final create = lib.lookupFunction<_EngineNewNative, _EngineNewDart>('sync_engine_new');
    final nodePtr = _toCString(nodeId);
    final docPtr = _toCString(docId);
    try {
      final handle = create(nodePtr, docPtr);
      if (handle == nullptr) {
        throw StateError('sync_engine_new returned null');
      }
      return NativeSyncEngine._(lib, handle);
    } finally {
      _free(nodePtr.cast());
      _free(docPtr.cast());
    }
  }

  Map<String, Object?> _consume(Pointer<Uint8> ptr) {
    if (ptr == nullptr) throw StateError('FFI returned null');
    try {
      final raw = _fromCString(ptr);
      final env = jsonDecode(raw) as Map<String, Object?>;
      if (env['ok'] != true) {
        throw StateError((env['error'] ?? 'unknown FFI error').toString());
      }
      return env['data'] as Map<String, Object?>;
    } finally {
      _stringFree(ptr);
    }
  }

  String mapSet(String key, Object? value, int nowMs) {
    final kPtr = _toCString(key);
    final vPtr = _toCString(jsonEncode(value));
    try {
      final data = _consume(_mapSet(_handle, kPtr, vPtr, nowMs));
      return data['digest'] as String;
    } finally {
      _free(kPtr.cast());
      _free(vPtr.cast());
    }
  }

  String setAdd(String setName, String element, int nowMs) {
    final sPtr = _toCString(setName);
    final ePtr = _toCString(element);
    try {
      final data = _consume(_setAdd(_handle, sPtr, ePtr, nowMs));
      return data['digest'] as String;
    } finally {
      _free(sPtr.cast());
      _free(ePtr.cast());
    }
  }

  String exportVaultSnapshot(int nowMs) {
    final data = _consume(_exportSnap(_handle, nowMs));
    return data['snapshot_json'] as String;
  }

  String importVaultSnapshot(String snapshotJson) {
    final sPtr = _toCString(snapshotJson);
    try {
      final data = _consume(_importSnap(_handle, sPtr));
      return data['digest'] as String;
    } finally {
      _free(sPtr.cast());
    }
  }

  String stateDigest() {
    final data = _consume(_stateDigest(_handle));
    return data['digest'] as String;
  }

  void close() {
    if (_handle != nullptr) {
      _engineFree(_handle);
      _handle = nullptr;
    }
  }
}
