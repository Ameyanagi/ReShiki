use reshiki_model::chemistry::ELEMENTS;
use std::collections::BTreeSet;

const MAX_ATOMS: usize = 256;

fn element(s: &str) -> Result<u8, String> {
    ELEMENTS
        .iter()
        .position(|e| e.symbol == s)
        .filter(|&z| z > 0)
        .map(|z| z as u8)
        .ok_or_else(|| format!("unknown element {s:?}"))
}

#[derive(Debug, Clone)]
pub struct Composition {
    pub(super) elements: Vec<u8>,
    pub(super) groups: Vec<Vec<u8>>,
    pub(super) variable: bool,
    pub(super) formula: Option<String>,
}

impl Composition {
    /// Flat chemical formula, with positive integer multiplicities.
    pub fn fixed(mut formula: &str, units: &[usize]) -> Result<Self, String> {
        let name = formula.to_owned();
        let mut numbers = vec![];
        while let Some(first) = formula.as_bytes().first() {
            if !first.is_ascii_uppercase() {
                return Err("expected a formula like Si or TiO2".into());
            }
            let len = if formula
                .as_bytes()
                .get(1)
                .is_some_and(u8::is_ascii_lowercase)
            {
                2
            } else {
                1
            };
            let z = element(&formula[..len])?;
            formula = &formula[len..];
            let end = formula
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(formula.len());
            let count = if end == 0 {
                1
            } else {
                formula[..end].parse::<usize>().unwrap_or(0)
            };
            if count == 0 || count > MAX_ATOMS - numbers.len() {
                return Err("use positive counts and at most 256 atoms per cell".into());
            }
            numbers.extend(std::iter::repeat_n(z, count));
            formula = &formula[end..];
        }
        if numbers.is_empty() || units.is_empty() || units.len() > 16 {
            return Err("provide a formula and 1 to 16 cell sizes".into());
        }
        numbers.sort_unstable();
        let mut groups = vec![];
        for &n in units {
            if n == 0 || n > MAX_ATOMS / numbers.len() {
                return Err("each cell needs 1 to 256 atoms".into());
            }
            let mut group = numbers.repeat(n);
            group.sort_unstable();
            if groups.contains(&group) {
                return Err("duplicate formula-unit count".into());
            }
            groups.push(group);
        }
        numbers.dedup();
        Ok(Self {
            elements: numbers,
            groups,
            variable: false,
            formula: Some(name),
        })
    }

    /// Enumerate every exact atom list, including all lower-dimensional subsystems.
    pub fn variable(elements: &str, max_atoms: usize) -> Result<Self, String> {
        let elements = elements
            .split(',')
            .map(|e| element(e.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        if !(2..=3).contains(&elements.len())
            || elements
                .iter()
                .enumerate()
                .any(|(i, z)| elements[..i].contains(z))
        {
            return Err("use two or three distinct elements like Na,Cl or Li,Al,O".into());
        }
        if !(elements.len()..=12).contains(&max_atoms) {
            return Err(format!(
                "use --max-atoms from {} to 12 for this system",
                elements.len()
            ));
        }
        let mut groups = vec![];
        for n in 1..=max_atoms {
            for rest in 0..=n {
                let max_c = if elements.len() == 3 { rest } else { 0 };
                for c in 0..=max_c {
                    let mut numbers = vec![elements[0]; n - rest];
                    numbers.extend(std::iter::repeat_n(elements[1], rest - c));
                    if c > 0 {
                        numbers.extend(std::iter::repeat_n(elements[2], c));
                    }
                    numbers.sort_unstable();
                    groups.push(numbers);
                }
            }
        }
        Ok(Self {
            elements,
            groups,
            variable: true,
            formula: None,
        })
    }
    /// Keep every explicitly planned cell. For each reduced composition, grow
    /// the smallest planned cell by factors of two without adding new ratios.
    pub fn grow_to(&mut self, limit: usize) -> Result<(), String> {
        let largest = self.max_atoms();
        if !(largest..=MAX_ATOMS).contains(&limit) {
            return Err(format!(
                "--grow-to must be {largest} to {MAX_ATOMS} atoms for these initial cells"
            ));
        }
        self.groups.sort_by_key(Vec::len);
        let mut seen: BTreeSet<_> = self.groups.iter().cloned().collect();
        let mut additions = vec![];
        for (index, numbers) in self.groups.iter().enumerate() {
            if !self.variable && index > 0 {
                break;
            }
            if self.variable
                && (2..=numbers.len()).any(|n| {
                    numbers
                        .chunk_by(|a, b| a == b)
                        .all(|g| g.len().is_multiple_of(n))
                })
            {
                continue;
            }
            let mut cell = numbers.clone();
            while cell.len() <= limit / 2 {
                cell = cell.iter().flat_map(|&z| [z, z]).collect();
                if seen.insert(cell.clone()) {
                    additions.push(cell.clone());
                }
            }
        }
        self.groups.extend(additions);
        self.groups.sort_by_key(Vec::len);
        Ok(())
    }

    pub fn symbols(&self) -> Vec<&'static str> {
        super::symbols(&self.elements)
    }
    pub fn is_variable(&self) -> bool {
        self.variable
    }
    /// Largest cell in the complete search, including growth stages.
    pub fn max_atoms(&self) -> usize {
        self.groups.iter().map(Vec::len).max().unwrap()
    }

    pub fn sizes(&self) -> usize {
        self.groups.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ternary_includes_all_subsystems_and_sizes() {
        let t = Composition::variable("Li,Al,O", 4).unwrap();
        assert_eq!(t.elements, [3, 13, 8]);
        assert_eq!(t.sizes(), 34);
        assert_eq!(
            t.groups
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            34
        );
        for expected in [
            vec![3, 8, 8, 13],
            vec![8, 8],
            vec![3, 13],
            vec![8, 13],
            vec![3, 8],
        ] {
            assert!(t.groups.contains(&expected));
        }
        assert_eq!(Composition::variable("Al,O,Li", 12).unwrap().sizes(), 454);
        assert!(Composition::variable("Li,Al,O", 2).is_err());
        assert!(Composition::variable("Li,Al,Li", 4).is_err());
        assert!(Composition::variable("Li,Al,O,F", 4).is_err());
    }

    #[test]
    fn staged_cells_preserve_stoichiometry_and_cover_missing_periods() {
        let mut f = Composition::fixed("Li5AlO4", &[2, 1]).unwrap();
        f.grow_to(160).unwrap();
        assert_eq!(
            f.groups.iter().map(Vec::len).collect::<Vec<_>>(),
            [10, 20, 40, 80, 160]
        );
        let mut v = Composition::variable("Li,Al,O", 4).unwrap();
        assert!(v.grow_to(3).is_err());
        assert!(v.grow_to(257).is_err());
        v.grow_to(16).unwrap();
        assert!(v.groups.windows(2).all(|g| g[0].len() <= g[1].len()));
        assert_eq!(
            v.groups.iter().collect::<BTreeSet<_>>().len(),
            v.groups.len()
        );
        assert!(
            v.groups
                .contains(&[vec![3; 4], vec![8; 8], vec![13; 4]].concat())
        );
        assert!(!v.groups.contains(&vec![3, 3, 3, 3, 8]));
        assert_eq!(
            Composition::fixed("Si", &[256]).unwrap().groups[0].len(),
            256
        );
    }

    #[test]
    fn parsing_and_bounds() {
        let f = Composition::fixed("TiO2", &[2, 4]).unwrap();
        assert_eq!(f.groups[0], [8, 8, 8, 8, 22, 22]);
        for bad in [
            "",
            "O0",
            "Xx",
            "Na(Cl)",
            "H257",
            "Na₂",
            "*",
            "H999999999999999999999999",
        ] {
            assert!(Composition::fixed(bad, &[1]).is_err());
        }
        assert!(Composition::fixed("NaCl", &[129]).is_err());
        assert!(Composition::variable("O,O", 3).is_err());
        let b = Composition::variable("Cl,Na", 3).unwrap();
        assert_eq!(b.sizes(), 9);
        assert!(b.groups.contains(&vec![11, 17, 17]));
        assert!(b.groups.contains(&vec![11, 11, 17]));
    }
}
