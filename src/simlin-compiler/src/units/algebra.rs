// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Units as products of powers of base units, each different one known by a
//! number.

use simlin_base::names::{Map, Names, Sym};

/// A unit. Two are equal when their numbers are.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct UnitId(u32);

pub const DIMENSIONLESS: UnitId = UnitId(0);

/// What agrees with every unit, and so does all that is made of it: the units
/// of a part that is told to be wrong, and of one that is made of too many
/// different units to go on with.
pub const ANY: UnitId = UnitId(1);

/// The most different base units that one is made of. Nobody writes one near it,
/// and a long chain of products would otherwise take its length squared.
pub const MOST: usize = 100;
pub const TOO_MANY: &str = "this is made of more than 100 different units";

/// Things and their exponents, in order of the things, none to the power 0.
pub type Powers = Vec<(u32, i32)>;

/// Multiplies a product by one more factor.
///
/// Exponents saturate, here and everywhere: a model file is anyone's text, and
/// `(m*m)^1073741824` has to come out as nonsense and not as a panic.
pub fn include(product: &mut Powers, factor: u32, power: i32) {
    match product.binary_search_by_key(&factor, |p| p.0) {
        Err(at) if power != 0 => product.insert(at, (factor, power)),
        Err(_) => {}
        Ok(at) => {
            product[at].1 = product[at].1.saturating_add(power);
            if product[at].1 == 0 {
                product.remove(at);
            }
        }
    }
}

/// Every unit met so far.
#[derive(Clone, Debug)]
pub struct Units {
    /// The name of each base unit, or none for one that stands for units still
    /// to be found.
    bases: Vec<Option<Sym>>,
    named: Map<Sym, UnitId>,
    all: Vec<Powers>,
    ids: Map<Powers, UnitId>,
    /// Products worked out before: of the first and the second to a power.
    products: Map<(UnitId, UnitId, i32), UnitId>,
}

impl Default for Units {
    fn default() -> Self {
        Units {
            bases: Vec::new(),
            named: Map::default(),
            // `DIMENSIONLESS`, and `ANY`, which no powers lead to.
            all: vec![Powers::new(), Powers::new()],
            ids: Map::from_iter([(Powers::new(), DIMENSIONLESS)]),
            products: Map::default(),
        }
    }
}

impl Units {
    pub fn powers(&self, unit: UnitId) -> &[(u32, i32)] {
        &self.all[unit.0 as usize]
    }

    /// How many powers are written down.
    #[cfg(test)]
    pub fn size(&self) -> usize {
        self.all.iter().map(Vec::len).sum()
    }

    /// The name of a base unit, or none for one that stands for units still to
    /// be found.
    pub fn name(&self, base: u32) -> Option<Sym> {
        self.bases[base as usize]
    }

    fn of_powers(&mut self, powers: Powers) -> UnitId {
        if powers.len() > MOST {
            return ANY;
        }
        if let Some(&unit) = self.ids.get(&powers) {
            return unit;
        }
        let unit = UnitId(self.all.len() as u32);
        self.all.push(powers.clone());
        self.ids.insert(powers, unit);
        unit
    }

    fn new_base(&mut self, name: Option<Sym>) -> UnitId {
        self.bases.push(name);
        self.of_powers(vec![(self.bases.len() as u32 - 1, 1)])
    }

    /// The base unit of a name.
    pub fn base(&mut self, name: Sym) -> UnitId {
        if let Some(&unit) = self.named.get(&name) {
            return unit;
        }
        let unit = self.new_base(Some(name));
        self.named.insert(name, unit);
        unit
    }

    /// A base unit unlike any other, to stand for units still to be found.
    pub fn stand_in(&mut self) -> UnitId {
        self.new_base(None)
    }

    /// `a` times `b` to the power `n`.
    pub fn times(&mut self, a: UnitId, b: UnitId, n: i32) -> UnitId {
        if b == DIMENSIONLESS || n == 0 {
            return a;
        }
        if a == DIMENSIONLESS && n == 1 {
            return b;
        }
        if a == ANY || b == ANY {
            return ANY;
        }
        if let Some(&unit) = self.products.get(&(a, b, n)) {
            return unit;
        }
        let mut product = self.powers(a).to_vec();
        for &(base, e) in self.powers(b) {
            include(&mut product, base, e.saturating_mul(n));
        }
        let unit = self.of_powers(product);
        self.products.insert((a, b, n), unit);
        unit
    }

    pub fn power(&mut self, a: UnitId, n: i32) -> UnitId {
        self.times(DIMENSIONLESS, a, n)
    }

    /// `a` without its factor `base` to the power `e`.
    pub fn without(&mut self, a: UnitId, base: u32, e: i32) -> UnitId {
        let base = self.of_powers(vec![(base, 1)]);
        self.times(a, base, e.saturating_neg())
    }

    /// The unit whose `n`th power is `a`, if there is one.
    pub fn root(&mut self, a: UnitId, n: i32) -> Option<UnitId> {
        if n.unsigned_abs() == 1 || a == ANY {
            return Some(self.power(a, n));
        }
        let one = |&(base, e): &(u32, i32)| (e % n == 0).then(|| (base, e / n));
        let root = self.powers(a).iter().map(one).collect::<Option<_>>()?;
        Some(self.of_powers(root))
    }

    /// The names of a unit's base units and their exponents, in the order of
    /// the names.
    pub fn written(&self, unit: UnitId, names: &Names) -> Vec<(String, i32)> {
        let name = |base| self.name(base).map_or("?", |name| names.str(name));
        let powers = self.powers(unit).iter();
        let mut all: Vec<(String, i32)> = powers.map(|&(b, e)| (name(b).to_string(), e)).collect();
        all.sort_unstable();
        all
    }

    /// A unit as a person writes it: `widget*meter^2/year`, `1/year`, `dmnl`.
    pub fn show(&self, unit: UnitId, names: &Names) -> String {
        if unit == DIMENSIONLESS {
            return "dmnl".to_string();
        }
        let all = self.written(unit, names);
        let (over, under): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| p.1 > 0);
        let one = |(name, e): &(String, i32)| match e.unsigned_abs() {
            1 => name.clone(),
            e => format!("{name}^{e}"),
        };
        let mut out = over.iter().map(one).collect::<Vec<_>>().join("*");
        if out.is_empty() {
            out.push('1');
        }
        under.iter().for_each(|p| out += &format!("/{}", one(p)));
        out
    }
}
