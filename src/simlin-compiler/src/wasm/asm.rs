// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The binary format of WebAssembly (<https://webassembly.github.io/spec/core/binary/>):
//! as much of it as a module of one plain function needs.

pub const I32: u8 = 0x7f;
pub const F64: u8 = 0x7c;
/// The type of a block that leaves nothing on the stack.
pub const EMPTY: u8 = 0x40;

macro_rules! ops {
    ($($name:ident $code:literal)*) => { $(pub const $name: u8 = $code;)* };
}

ops! {
    IF 0x04 ELSE 0x05 END 0x0b DROP 0x1a SELECT 0x1b
    I32_EQZ 0x45 I32_SUB 0x6b I32_ADD 0x6a I32_MUL 0x6c I32_AND 0x71 I32_OR 0x72 I32_SHR_U 0x76
    F64_NE 0x62 F64_LT 0x63 F64_GT 0x64 F64_LE 0x65 F64_GE 0x66
    F64_ABS 0x99 F64_FLOOR 0x9c F64_TRUNC 0x9d F64_NEAREST 0x9e F64_SQRT 0x9f
    F64_ADD 0xa0 F64_SUB 0xa1 F64_MUL 0xa2 F64_DIV 0xa3
    F64_FROM_I32 0xb7
}

fn leb(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn sized(out: &mut Vec<u8>, bytes: &[u8]) {
    leb(out, bytes.len() as u32);
    out.extend(bytes);
}

/// The instructions of a function.
#[derive(Default)]
pub struct Code(Vec<u8>);

impl Code {
    pub fn ops(&mut self, ops: &[u8]) {
        self.0.extend(ops);
    }

    fn with(&mut self, op: u8, n: u32) {
        self.0.push(op);
        leb(&mut self.0, n);
    }

    pub fn get(&mut self, local: u32) {
        self.with(0x20, local);
    }

    pub fn set(&mut self, local: u32) {
        self.with(0x21, local);
    }

    pub fn tee(&mut self, local: u32) {
        self.with(0x22, local);
    }

    pub fn call(&mut self, f: u32) {
        self.with(0x10, f);
    }

    pub fn i32(&mut self, mut v: i32) {
        self.0.push(0x41);
        while !(-64..64).contains(&v) {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8 & 0x7f);
    }

    pub fn f64(&mut self, v: f64) {
        self.0.push(0x44);
        self.0.extend(v.to_le_bytes());
    }

    /// Reads the number that is `n` numbers past the address on the stack.
    pub fn load(&mut self, n: u32) {
        self.ops(&[0x2b, 3]);
        leb(&mut self.0, n * 8);
    }

    /// Writes the number on the stack `n` numbers past the address under it.
    pub fn store(&mut self, n: u32) {
        self.ops(&[0x39, 3]);
        leb(&mut self.0, n * 8);
    }
}

/// A function's locals after its parameters, those given back being used again.
#[derive(Default)]
pub struct Locals {
    parameters: u32,
    types: Vec<u8>,
    free: Vec<u32>,
}

impl Locals {
    pub fn new(parameters: usize) -> Locals {
        Locals {
            parameters: parameters as u32,
            ..Locals::default()
        }
    }

    fn type_of(&self, local: u32) -> u8 {
        self.types[(local - self.parameters) as usize]
    }

    pub fn take(&mut self, ty: u8) -> u32 {
        if let Some(i) = self.free.iter().rposition(|&l| self.type_of(l) == ty) {
            return self.free.swap_remove(i);
        }
        self.types.push(ty);
        self.parameters + self.types.len() as u32 - 1
    }

    pub fn give(&mut self, local: u32) {
        self.free.push(local);
    }
}

/// A function that a module takes from its host.
pub struct Import {
    pub name: &'static str,
    pub takes: &'static [u8],
    pub gives: &'static [u8],
}

/// A module of one function, `run`, which gives nothing and works in its host's
/// memory. The functions that it takes from its host come before its own, by their
/// places in the list.
pub fn module(imports: &[&Import], takes: &[u8], locals: &Locals, code: &Code) -> Vec<u8> {
    let own = imports.len() as u32;
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut section = |id: u8, count: u32, bytes: &[u8]| {
        let mut section = Vec::with_capacity(bytes.len() + 5);
        leb(&mut section, count);
        section.extend(bytes);
        out.push(id);
        sized(&mut out, &section);
    };
    // Each function has a type of its own.
    let mut types = Vec::new();
    let of_imports = imports.iter().map(|i| (i.takes, i.gives));
    for (takes, gives) in of_imports.chain([(takes, &[][..])]) {
        types.push(0x60);
        sized(&mut types, takes);
        sized(&mut types, gives);
    }
    section(1, own + 1, &types);
    let mut host = Vec::new();
    for (import, ty) in imports.iter().zip(0..) {
        sized(&mut host, HOST);
        sized(&mut host, import.name.as_bytes());
        host.push(0);
        leb(&mut host, ty);
    }
    sized(&mut host, HOST);
    sized(&mut host, b"memory");
    // Of any size.
    host.extend([2, 0, 0]);
    section(2, own + 1, &host);
    let mut number = Vec::new();
    leb(&mut number, own);
    section(3, 1, &number);
    let mut export = Vec::new();
    sized(&mut export, b"run");
    export.push(0);
    leb(&mut export, own);
    section(7, 1, &export);
    let mut body = Vec::with_capacity(code.0.len() + 64);
    let runs: Vec<&[u8]> = locals.types.chunk_by(|a, b| a == b).collect();
    leb(&mut body, runs.len() as u32);
    for run in runs {
        leb(&mut body, run.len() as u32);
        body.push(run[0]);
    }
    body.extend(&code.0);
    body.push(END);
    let mut bodies = Vec::with_capacity(body.len() + 5);
    sized(&mut bodies, &body);
    section(10, 1, &bodies);
    out
}

/// What a module calls its host.
const HOST: &[u8] = b"engine";
