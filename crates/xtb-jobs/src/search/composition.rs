use reshiki_model::chemistry::ELEMENTS;

fn element(s: &str) -> Result<u8, String> {
    ELEMENTS
        .iter()
        .position(|e| e.symbol == s)
        .filter(|&z| z > 0)
        .map(|z| z as u8)
        .ok_or_else(|| format!("unknown element {s:?}"))
}

#[derive(Debug)]
pub struct Composition {
    pub(super) elements: Vec<u8>,
    pub(super) groups: Vec<Vec<u8>>,
    pub(super) variable: bool,
}

impl Composition {
    /// Flat chemical formula, with positive integer multiplicities.
    pub fn fixed(mut formula: &str, units: &[usize]) -> Result<Self, String> {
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
            if count == 0 || count > 64 - numbers.len() {
                return Err("use positive counts and at most 64 atoms per cell".into());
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
            if n == 0 || n > 64 / numbers.len() {
                return Err("each cell needs 1 to 64 atoms".into());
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
        })
    }

    /// Sweep *all* (nA,nB) including pure references and multiple cell sizes.
    pub fn binary(elements: &str, max_atoms: usize) -> Result<Self, String> {
        let elements = elements
            .split(',')
            .map(|e| element(e.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        if elements.len() != 2 || elements[0] == elements[1] || !(2..=12).contains(&max_atoms) {
            return Err(
                "use two different elements like Na,Cl and a maximum of 2 to 12 atoms".into(),
            );
        }
        let mut groups = vec![];
        for n in 1..=max_atoms {
            for b in 0..=n {
                let mut numbers = vec![elements[0]; n - b];
                numbers.extend(std::iter::repeat_n(elements[1], b));
                numbers.sort_unstable();
                groups.push(numbers);
            }
        }
        Ok(Self {
            elements,
            groups,
            variable: true,
        })
    }
    pub fn sizes(&self) -> usize {
        self.groups.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing_and_bounds() {
        let f = Composition::fixed("TiO2", &[2, 4]).unwrap();
        assert_eq!(f.groups[0], [8, 8, 8, 8, 22, 22]);
        for bad in [
            "",
            "O0",
            "Xx",
            "Na(Cl)",
            "H65",
            "Na₂",
            "*",
            "H999999999999999999999999",
        ] {
            assert!(Composition::fixed(bad, &[1]).is_err());
        }
        assert!(Composition::fixed("NaCl", &[33]).is_err());
        assert!(Composition::binary("O,O", 3).is_err());
        let b = Composition::binary("Cl,Na", 3).unwrap();
        assert_eq!(b.sizes(), 9);
        assert!(b.groups.contains(&vec![11, 17, 17]));
        assert!(b.groups.contains(&vec![11, 11, 17]));
    }
}
