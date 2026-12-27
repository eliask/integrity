// Pure-JS, zero-dependency WebAssembly basic-block instruction counter ("fuel" meter).
//
// Adds a mutable `i64` global exported as `__tp_fuel` and inserts:
//   global.get $fuel; i64.const <block_len>; i64.add; global.set $fuel
// at the start of every basic block in the Code section. Zero variance across runs and
// independent of host load or external binaries.

function readULEB(bytes, pos) {
  let result = 0;
  let shift = 0;
  while (true) {
    const b = bytes[pos++];
    result |= (b & 0x7f) << shift;
    if ((b & 0x80) === 0) return [result >>> 0, pos];
    shift += 7;
  }
}

function skipLEB(bytes, pos) {
  while ((bytes[pos++] & 0x80) !== 0) {
    // continue
  }
  return pos;
}

function writeULEB(out, value) {
  let v = value >>> 0;
  do {
    let b = v & 0x7f;
    v >>>= 7;
    if (v !== 0) b |= 0x80;
    out.push(b);
  } while (v !== 0);
}

function writeSLEB64(out, value) {
  let v = BigInt(value);
  while (true) {
    let b = Number(v & 0x7fn);
    v >>= 7n;
    const done = (v === 0n && (b & 0x40) === 0) || (v === -1n && (b & 0x40) !== 0);
    if (!done) b |= 0x80;
    out.push(b);
    if (done) break;
  }
}

function parseSections(wasm) {
  const bytes = wasm instanceof Uint8Array ? wasm : new Uint8Array(wasm);
  if (
    bytes.length < 8 ||
    bytes[0] !== 0x00 ||
    bytes[1] !== 0x61 ||
    bytes[2] !== 0x73 ||
    bytes[3] !== 0x6d
  ) {
    throw new Error("not a valid WebAssembly binary");
  }
  const sections = [];
  let pos = 8;
  while (pos < bytes.length) {
    const id = bytes[pos++];
    const [size, next] = readULEB(bytes, pos);
    sections.push({ id, payload: bytes.subarray(next, next + size) });
    pos = next + size;
  }
  return sections;
}

function encodeSection(id, payload) {
  const out = [id];
  writeULEB(out, payload.length);
  const res = new Uint8Array(out.length + payload.length);
  res.set(out, 0);
  res.set(payload, out.length);
  return res;
}

function countImportedGlobals(importPayload) {
  let pos = 0;
  let count;
  [count, pos] = readULEB(importPayload, pos);
  let globals = 0;
  for (let i = 0; i < count; i += 1) {
    let len;
    [len, pos] = readULEB(importPayload, pos);
    pos += len;
    [len, pos] = readULEB(importPayload, pos);
    pos += len;
    const kind = importPayload[pos++];
    if (kind === 0x00) {
      // func
      pos = skipLEB(importPayload, pos);
    } else if (kind === 0x01) {
      // table
      pos += 1;
      const flags = importPayload[pos++];
      pos = skipLEB(importPayload, pos);
      if (flags & 1) pos = skipLEB(importPayload, pos);
    } else if (kind === 0x02) {
      // memory
      const flags = importPayload[pos++];
      pos = skipLEB(importPayload, pos);
      if (flags & 1) pos = skipLEB(importPayload, pos);
    } else if (kind === 0x03) {
      // global
      globals += 1;
      pos += 2;
    } else {
      throw new Error(`unsupported import kind ${kind}`);
    }
  }
  return globals;
}

function skipGlobalExpr(payload, pos) {
  while (true) {
    const op = payload[pos++];
    if (op === 0x0b) return pos;
    if (op === 0x41 || op === 0x42 || op === 0x23 || op === 0xd2) {
      pos = skipLEB(payload, pos);
    } else if (op === 0x43) {
      pos += 4;
    } else if (op === 0x44) {
      pos += 8;
    } else if (op === 0xd0) {
      pos += 1;
    } else if (op === 0xfd) {
      const [sub, next] = readULEB(payload, pos);
      pos = next;
      if (sub === 12) pos += 16;
    } else {
      throw new Error(`unsupported init expr opcode 0x${op.toString(16)}`);
    }
  }
}

function appendGlobal(globalPayload) {
  const out = [];
  let count = 0;
  let rest = new Uint8Array(0);
  if (globalPayload) {
    let pos = 0;
    [count, pos] = readULEB(globalPayload, pos);
    rest = globalPayload.subarray(pos);
  }
  writeULEB(out, count + 1);
  // Existing globals stay unchanged; new mutable i64 global = 0 appended at index `imported + count`.
  const added = [0x7e, 0x01, 0x42, 0x00, 0x0b];
  const res = new Uint8Array(out.length + rest.length + added.length);
  res.set(out, 0);
  res.set(rest, out.length);
  res.set(added, out.length + rest.length);
  return { payload: res, localIndex: count };
}

function appendExport(exportPayload, name, globalIndex) {
  const out = [];
  let count = 0;
  let rest = new Uint8Array(0);
  if (exportPayload) {
    let pos = 0;
    [count, pos] = readULEB(exportPayload, pos);
    rest = exportPayload.subarray(pos);
  }
  writeULEB(out, count + 1);
  const nameBytes = new TextEncoder().encode(name);
  const added = [];
  writeULEB(added, nameBytes.length);
  for (const b of nameBytes) added.push(b);
  added.push(0x03); // global export kind
  writeULEB(added, globalIndex);
  const res = new Uint8Array(out.length + rest.length + added.length);
  res.set(out, 0);
  res.set(rest, out.length);
  res.set(added, out.length + rest.length);
  return res;
}

// Compute the byte length of the immediate(s) for one WASM instruction starting right after opcode.
function instructionEnd(bytes, op, pos) {
  switch (op) {
    // Control with blocktype
    case 0x02: // block
    case 0x03: // loop
    case 0x04: // if
      return (bytes[pos] & 0x80) === 0 ? pos + 1 : skipLEB(bytes, pos);
    case 0x0c: // br
    case 0x0d: // br_if
    case 0x10: // call
    case 0x20: // local.get
    case 0x21: // local.set
    case 0x22: // local.tee
    case 0x23: // global.get
    case 0x24: // global.set
    case 0x25: // table.get
    case 0x26: // table.set
    case 0x3f: // memory.size
    case 0x40: // memory.grow
    case 0x41: // i32.const
    case 0x42: // i64.const
    case 0xd0: // ref.null
    case 0xd2: // ref.func
      return skipLEB(bytes, pos);
    case 0x0e: {
      // br_table
      let n;
      [n, pos] = readULEB(bytes, pos);
      for (let i = 0; i <= n; i += 1) pos = skipLEB(bytes, pos);
      return pos;
    }
    case 0x11: // call_indirect
    case 0x1c: {
      // select t*
      if (op === 0x11) {
        pos = skipLEB(bytes, pos);
        return skipLEB(bytes, pos);
      }
      let n;
      [n, pos] = readULEB(bytes, pos);
      for (let i = 0; i < n; i += 1) pos = skipLEB(bytes, pos);
      return pos;
    }
    // Load/store memarg (flags/align + offset; multi-memory bit 0x40 adds memidx)
    case 0x28: case 0x29: case 0x2a: case 0x2b:
    case 0x2c: case 0x2d: case 0x2e: case 0x2f:
    case 0x30: case 0x31: case 0x32: case 0x33:
    case 0x34: case 0x35: case 0x36: case 0x37:
    case 0x38: case 0x39: case 0x3a: case 0x3b:
    case 0x3c: case 0x3d: case 0x3e: {
      let flags;
      [flags, pos] = readULEB(bytes, pos);
      if (flags & 0x40) pos = skipLEB(bytes, pos);
      return skipLEB(bytes, pos);
    }
    case 0x43: // f32.const
      return pos + 4;
    case 0x44: // f64.const
      return pos + 8;
    case 0xfc: {
      // misc/bulk-memory/saturating-trunc
      let sub;
      [sub, pos] = readULEB(bytes, pos);
      if (sub === 8) {
        // memory.init
        pos = skipLEB(bytes, pos);
        return skipLEB(bytes, pos);
      }
      if (sub === 9 || sub === 11 || sub === 13 || sub === 15 || sub === 16 || sub === 17) {
        return skipLEB(bytes, pos);
      }
      if (sub === 10 || sub === 12 || sub === 14) {
        // memory.copy, table.init, table.copy
        pos = skipLEB(bytes, pos);
        return skipLEB(bytes, pos);
      }
      return pos;
    }
    case 0xfd: {
      // SIMD
      let sub;
      [sub, pos] = readULEB(bytes, pos);
      if (sub <= 11 || sub === 92 || sub === 93) {
        // v128 load/store variants
        let flags;
        [flags, pos] = readULEB(bytes, pos);
        if (flags & 0x40) pos = skipLEB(bytes, pos);
        return skipLEB(bytes, pos);
      }
      if (sub === 12 || sub === 13) {
        return pos + 16; // v128.const / i8x16.shuffle
      }
      if (sub >= 21 && sub <= 34) {
        return pos + 1; // extract/replace lane
      }
      if (sub >= 84 && sub <= 91) {
        // load*_lane / store*_lane
        let flags;
        [flags, pos] = readULEB(bytes, pos);
        if (flags & 0x40) pos = skipLEB(bytes, pos);
        pos = skipLEB(bytes, pos);
        return pos + 1;
      }
      return pos;
    }
    default:
      return pos;
  }
}

function emitFuelAdd(out, fuelGlobalIndex, count) {
  if (count <= 0) return;
  out.push(0x23); // global.get
  writeULEB(out, fuelGlobalIndex);
  out.push(0x42); // i64.const
  writeSLEB64(out, count);
  out.push(0x7c); // i64.add
  out.push(0x24); // global.set
  writeULEB(out, fuelGlobalIndex);
}

function instrumentFunctionBody(body, fuelGlobalIndex) {
  let pos = 0;
  let localDeclCount;
  [localDeclCount, pos] = readULEB(body, pos);
  for (let i = 0; i < localDeclCount; i += 1) {
    pos = skipLEB(body, pos);
    pos += 1; // valtype
  }
  const localsEnd = pos;
  const codeEnd = body.length;

  // Walk instructions and group into basic blocks.
  // Each block records its slice [start, end) and instruction count, plus whether a fuel bump
  // should be emitted right before it.
  const out = [];
  for (let i = 0; i < localsEnd; i += 1) out.push(body[i]);

  let depth = 0;
  let blockStart = localsEnd;
  let blockCount = 0;

  const flushBlock = (end) => {
    if (blockCount > 0) emitFuelAdd(out, fuelGlobalIndex, blockCount);
    for (let i = blockStart; i < end; i += 1) out.push(body[i]);
    blockStart = end;
    blockCount = 0;
  };

  while (pos < codeEnd) {
    const instrStart = pos;
    const op = body[pos++];
    const instrEnd = instructionEnd(body, op, pos);
    pos = instrEnd;

    if (op === 0x02 || op === 0x03 || op === 0x04) {
      // block / loop / if: count this control op in current block, then start a new block inside.
      depth += 1;
      blockCount += 1;
      flushBlock(instrEnd);
    } else if (op === 0x05) {
      // else: flush prior branch body, emit `else`, start new block inside else.
      flushBlock(instrStart);
      out.push(0x05);
      blockStart = instrEnd;
      blockCount = 0;
    } else if (op === 0x0b) {
      // end: flush block before `end`, emit `end`, start new block after `end` if still inside fn.
      flushBlock(instrStart);
      out.push(0x0b);
      blockStart = instrEnd;
      blockCount = 0;
      if (depth === 0) break;
      depth -= 1;
    } else if (op === 0x00 || op === 0x0c || op === 0x0d || op === 0x0e || op === 0x0f || op === 0x10 || op === 0x11) {
      // Terminators / calls: count and flush so the following instruction begins a fresh block.
      blockCount += 1;
      flushBlock(instrEnd);
    } else {
      blockCount += 1;
    }
  }
  return Uint8Array.from(out);
}

/**
 * The number of WebAssembly SIMD (v128) instructions in a module's code: zero for a module that
 * loads on an engine without SIMD, more for one built with `+simd128`.
 */
export function countSimdInstructions(wasm) {
  const codeSec = parseSections(wasm).find((s) => s.id === 10);
  if (!codeSec) return 0;
  const code = codeSec.payload;
  let [fnCount, pos] = readULEB(code, 0);
  let simd = 0;
  for (let i = 0; i < fnCount; i += 1) {
    let size;
    [size, pos] = readULEB(code, pos);
    const body = code.subarray(pos, pos + size);
    pos += size;
    let at;
    let localDecls;
    [localDecls, at] = readULEB(body, 0);
    for (let d = 0; d < localDecls; d += 1) at = skipLEB(body, at) + 1;
    while (at < body.length) {
      const op = body[at++];
      if (op === 0xfd) simd += 1;
      at = instructionEnd(body, op, at);
    }
  }
  return simd;
}

function instrumentCodeSection(codePayload, fuelGlobalIndex) {
  let pos = 0;
  let fnCount;
  [fnCount, pos] = readULEB(codePayload, pos);
  const bodies = [];
  let totalLen = 0;
  const header = [];
  writeULEB(header, fnCount);
  totalLen += header.length;

  for (let i = 0; i < fnCount; i += 1) {
    let bodySize;
    [bodySize, pos] = readULEB(codePayload, pos);
    const body = codePayload.subarray(pos, pos + bodySize);
    pos += bodySize;
    const newBody = instrumentFunctionBody(body, fuelGlobalIndex);
    const sizePrefix = [];
    writeULEB(sizePrefix, newBody.length);
    bodies.push([sizePrefix, newBody]);
    totalLen += sizePrefix.length + newBody.length;
  }

  const out = new Uint8Array(totalLen);
  let cursor = 0;
  out.set(header, cursor);
  cursor += header.length;
  for (const [prefix, body] of bodies) {
    out.set(prefix, cursor);
    cursor += prefix.length;
    out.set(body, cursor);
    cursor += body.length;
  }
  return out;
}

/**
 * Instrument a WebAssembly module with basic-block instruction counting.
 * Returns a new Uint8Array exporting a mutable i64 WebAssembly.Global named `__tp_fuel`.
 */
export function instrumentWasm(wasm, exportName = "__tp_fuel") {
  const sections = parseSections(wasm);
  const importSec = sections.find((s) => s.id === 2);
  const importedGlobals = importSec ? countImportedGlobals(importSec.payload) : 0;

  let globalSec = sections.find((s) => s.id === 6);
  const { payload: newGlobalPayload, localIndex } = appendGlobal(globalSec?.payload);
  const fuelGlobalIndex = importedGlobals + localIndex;

  let exportSec = sections.find((s) => s.id === 7);
  const newExportPayload = appendExport(exportSec?.payload, exportName, fuelGlobalIndex);

  const codeSec = sections.find((s) => s.id === 10);
  if (!codeSec) throw new Error("WebAssembly module has no Code section");
  const newCodePayload = instrumentCodeSection(codeSec.payload, fuelGlobalIndex);

  // Re-emit sections in valid WASM canonical order: 1..5, 6 (global), 7 (export), 8..12, custom (0) in place.
  const outParts = [new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00])];
  let wroteGlobal = false;
  let wroteExport = false;
  for (const sec of sections) {
    if (sec.id === 6) {
      outParts.push(encodeSection(6, newGlobalPayload));
      wroteGlobal = true;
    } else if (sec.id === 7) {
      if (!wroteGlobal) {
        outParts.push(encodeSection(6, newGlobalPayload));
        wroteGlobal = true;
      }
      outParts.push(encodeSection(7, newExportPayload));
      wroteExport = true;
    } else if (sec.id === 10) {
      if (!wroteGlobal) {
        outParts.push(encodeSection(6, newGlobalPayload));
        wroteGlobal = true;
      }
      if (!wroteExport) {
        outParts.push(encodeSection(7, newExportPayload));
        wroteExport = true;
      }
      outParts.push(encodeSection(10, newCodePayload));
    } else if (sec.id === 0) {
      // Drop custom sections (names/debug) since code offsets changed.
      continue;
    } else {
      if (sec.id > 6 && !wroteGlobal) {
        outParts.push(encodeSection(6, newGlobalPayload));
        wroteGlobal = true;
      }
      if (sec.id > 7 && !wroteExport) {
        outParts.push(encodeSection(7, newExportPayload));
        wroteExport = true;
      }
      outParts.push(encodeSection(sec.id, sec.payload));
    }
  }
  if (!wroteGlobal) outParts.push(encodeSection(6, newGlobalPayload));
  if (!wroteExport) outParts.push(encodeSection(7, newExportPayload));

  const total = outParts.reduce((acc, p) => acc + p.length, 0);
  const result = new Uint8Array(total);
  let off = 0;
  for (const p of outParts) {
    result.set(p, off);
    off += p.length;
  }
  return result;
}

/** Reset the module's fuel counter and return the exact fuel consumed by `fn()`. */
export function measureFuel(tp, fn) {
  const fuelGlobal = tp.wasm.exports.__tp_fuel;
  if (!fuelGlobal) {
    throw new Error("module was not instrumented with instrumentWasm()");
  }
  fuelGlobal.value = 0n;
  const result = fn();
  return { result, fuel: fuelGlobal.value };
}
