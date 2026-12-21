//! Graphes en braille : 2 × 4 points par caractère. Une case vide est une espace (U+2800 s'affiche
//! en points pâles dans certaines polices).

const LEFT: [u32; 4] = [0x01, 0x02, 0x04, 0x40];
const RIGHT: [u32; 4] = [0x08, 0x10, 0x20, 0x80];

fn cell(bits: u32) -> char {
    if bits == 0 { ' ' } else { char::from_u32(0x2800 + bits).unwrap_or(' ') }
}

/// Valeur de la colonne de points `x` sur `cols`, si la courbe l'a déjà atteinte.
/// `total` = nombre de valeurs attendues à la fin : le tracé avance de gauche à droite.
fn sample(values: &[f64], x: usize, cols: usize, total: usize) -> Option<f64> {
    let total = total.max(values.len()).max(1);
    let i = x * total / cols;
    values.get(i).copied()
}

/// Aire sous la courbe : `width` caractères × `height` lignes.
pub fn area(values: &[f64], width: usize, height: usize, max: f64, total: usize) -> Vec<String> {
    let (cols, rows) = (width * 2, height * 4);
    let level = |x: usize| sample(values, x, cols, total).map(|v| ((v / max).clamp(0.0, 1.0) * rows as f64).round() as usize);
    (0..height)
        .map(|line| {
            (0..width)
                .map(|c| {
                    let mut bits = 0;
                    for side in 0..2 {
                        let Some(h) = level(c * 2 + side) else { continue };
                        for d in 0..4 {
                            let from_bottom = (height - 1 - line) * 4 + (3 - d);
                            if from_bottom < h {
                                bits |= if side == 0 { LEFT[d] } else { RIGHT[d] };
                            }
                        }
                    }
                    cell(bits)
                })
                .collect()
        })
        .collect()
}

/// Courbe d'un point par colonne.
pub fn line(values: &[f64], width: usize, height: usize, max: f64, total: usize) -> Vec<String> {
    let (cols, rows) = (width * 2, height * 4);
    let mut grid = vec![vec![0u32; width]; height];
    for x in 0..cols {
        let Some(v) = sample(values, x, cols, total) else { break };
        let y = ((v / max).clamp(0.0, 1.0) * (rows - 1) as f64).round() as usize;
        let row = height - 1 - y / 4;
        let d = 3 - y % 4;
        grid[row][x / 2] |= if x % 2 == 0 { LEFT[d] } else { RIGHT[d] };
    }
    grid.into_iter().map(|r| r.into_iter().map(cell).collect()).collect()
}

/// Échelle lisible au-dessus du maximum (marge de 10 %).
pub fn scale(values: impl Iterator<Item = f64>, floor: f64) -> f64 {
    values.fold(floor, f64::max) * 1.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_area_is_full_braille() {
        assert_eq!(area(&[1.0, 1.0], 1, 1, 1.0, 2), vec!["⣿".to_string()]);
    }

    #[test]
    fn empty_cells_are_spaces() {
        let rows = area(&[0.0], 3, 2, 1.0, 1);
        assert!(rows.iter().all(|r| r.chars().all(|c| c == ' ')));
        assert_eq!(rows[0].chars().count(), 3);
    }

    #[test]
    fn area_grows_left_to_right_while_running() {
        // 2 valeurs sur 8 attendues : seul le premier quart est dessiné
        let row = &area(&[1.0, 1.0], 4, 1, 1.0, 8)[0];
        assert_eq!(row, "⣿   ");
    }

    #[test]
    fn line_puts_one_dot_per_column() {
        let rows = line(&[0.0, 1.0], 1, 1, 1.0, 2);
        // bas à gauche (point 7 = 0x40) + haut à droite (point 4 = 0x08)
        assert_eq!(rows[0], char::from_u32(0x2800 + 0x40 + 0x08).unwrap().to_string());
    }
}
