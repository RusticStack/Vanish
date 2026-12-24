//! Lines, blocks and shades (U+2500 to U+259F) and the arrows of Powerline prompts.
//!
//! They have to meet in the next cell and in the next row. A font's do so only at the line height
//! it was made for, and its shades reach into the row above.

/// A cell in pixels of the display.
#[derive(Debug, Clone, Copy)]
pub struct Cell {
    pub width: i32,
    pub height: i32,
    /// How thick a light line is.
    pub light: i32,
}

/// A part of a shape. Whole numbers are pixels from the cell's top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    },
    /// The whole cell with this much of the color.
    Shade(f32),
    /// A light line from the first point to the last, bent towards the one between.
    Bent([(f32, f32); 3]),
    Triangle([(f32, f32); 3]),
}

/// The lines of U+2500 to U+257F that go from the middle of the cell to its left, top, right and
/// bottom: 1 is light, 2 heavy, 3 double. Diagonals have none.
const ARMS: [&str; 8] = [
    "1010 2020 0101 0202 1010 2020 0101 0202 1010 2020 0101 0202 0011 0021 0012 0022",
    "1001 2001 1002 2002 0110 0120 0210 0220 1100 2100 1200 2200 0111 0121 0211 0112",
    "0212 0221 0122 0222 1101 2101 1201 1102 1202 2201 2102 2202 1011 2011 1021 2021",
    "1012 2012 1022 2022 1110 2110 1120 2120 1210 2210 1220 2220 1111 2111 1121 2121",
    "1211 1112 1212 2211 1221 2112 1122 2221 2122 2212 1222 2222 1010 2020 0101 0202",
    "3030 0303 0031 0013 0033 3001 1003 3003 0130 0310 0330 3100 1300 3300 0131 0313",
    "0333 3101 1303 3303 3031 1013 3033 3130 1310 3330 3131 1313 3333 0011 1001 1100",
    "0110 0000 0000 0000 1000 0100 0010 0001 2000 0200 0020 0002 1020 0102 2010 0201",
];

/// The quarters U+2596 to U+259F fill: 1 top left, 2 top right, 4 bottom left, 8 bottom right.
const QUARTERS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];

pub fn is_shape(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}' | '\u{e0b0}'..='\u{e0b3}')
}

/// Gives the parts of a character that [`is_shape`].
#[allow(clippy::cast_precision_loss)]
pub fn draw(c: char, cell: Cell, mut put: impl FnMut(Part)) {
    let (width, height) = (cell.width as f32, cell.height as f32);
    let straight = |from: (f32, f32), to: (f32, f32)| {
        Part::Bent([
            from,
            (f32::midpoint(from.0, to.0), f32::midpoint(from.1, to.1)),
            to,
        ])
    };
    match u32::from(c) {
        code @ 0x256d..=0x2570 => arc(code, cell, put),
        code @ 0x2571..=0x2573 => {
            if code != 0x2572 {
                put(straight((0.0, height), (width, 0.0)));
            }
            if code != 0x2571 {
                put(straight((0.0, 0.0), (width, height)));
            }
        }
        code @ 0x2500..=0x257f => {
            let arms = arms(code);
            match code {
                0x2504..=0x2507 => dashes(arms, 3, cell, put),
                0x2508..=0x250b => dashes(arms, 4, cell, put),
                0x254c..=0x254f => dashes(arms, 2, cell, put),
                _ => lines(arms, cell, put),
            }
        }
        code @ 0x2580..=0x259f => block(code, cell, put),
        code @ 0xe0b0..=0xe0b3 => {
            let (flat, tip) = if code < 0xe0b2 {
                (0.0, width)
            } else {
                (width, 0.0)
            };
            let tip = (tip, height / 2.0);
            if code % 2 == 0 {
                put(Part::Triangle([(flat, 0.0), tip, (flat, height)]));
            } else {
                put(straight((flat, 0.0), tip));
                put(straight(tip, (flat, height)));
            }
        }
        _ => {}
    }
}

fn arms(code: u32) -> [u8; 4] {
    let index = (code - 0x2500) as usize;
    let digits = &ARMS[index / 16].as_bytes()[index % 16 * 5..][..4];
    std::array::from_fn(|arm| digits[arm] - b'0')
}

fn thickness(weight: u8, cell: Cell) -> i32 {
    match weight {
        0 => 0,
        2 => 2 * cell.light,
        _ => cell.light,
    }
}

/// Where a line of this thickness starts that is `offset` away from the middle of `size`.
fn edge(size: i32, thick: i32, offset: i32) -> i32 {
    (size - thick) / 2 + offset
}

/// A rectangle by its extent along a line and across it.
fn bar(vertical: bool, along: (i32, i32), across: (i32, i32)) -> Part {
    let (x, y) = if vertical {
        (across, along)
    } else {
        (along, across)
    };
    Part::Rect {
        left: x.0,
        top: y.0,
        right: x.1,
        bottom: y.1,
    }
}

fn lines(arms: [u8; 4], cell: Cell, mut put: impl FnMut(Part)) {
    // How far each of a double line's two is from the middle.
    let apart = cell.light;
    let off = |weight: u8| if weight == 3 { apart } else { 0 };
    for (arm, &weight) in arms.iter().enumerate() {
        let vertical = arm % 2 == 1;
        let opposite = arms[(arm + 2) % 4];
        // The arms at its two sides: left and right of a vertical one, else above and below.
        let sides = (
            arms[usize::from(!vertical)],
            arms[3 - usize::from(vertical)],
        );
        let (size, other_size) = if vertical {
            (cell.height, cell.width)
        } else {
            (cell.width, cell.height)
        };
        let thick = thickness(weight, cell);
        let crossed = thickness(sides.0, cell).max(thickness(sides.1, cell));
        // Where it starts, counted from the middle towards its end.
        let mut line = |offset: i32, start: i32| {
            let along = if arm < 2 {
                (0, edge(size, crossed, -start) + crossed)
            } else {
                (edge(size, crossed, start), size)
            };
            let across = edge(other_size, thick, offset);
            put(bar(vertical, along, (across, across + thick)));
        };
        match weight {
            0 => {}
            3 => {
                for (offset, side, other) in [(-apart, sides.0, sides.1), (apart, sides.1, sides.0)]
                {
                    // An inner line ends where it meets the arm at its side; the outer line of a
                    // corner goes around the other one.
                    let start = match (side, opposite) {
                        (0, 0) => -off(other),
                        (side, _) => off(side),
                    };
                    line(offset, start);
                }
            }
            _ => {
                let start = match (opposite, sides) {
                    (0, (3, 3)) => apart,
                    (0, (3, _) | (_, 3)) => -apart,
                    _ => 0,
                };
                line(0, start);
            }
        }
    }
}

fn dashes(arms: [u8; 4], count: i32, cell: Cell, mut put: impl FnMut(Part)) {
    let vertical = arms[1] != 0;
    let (size, other_size) = if vertical {
        (cell.height, cell.width)
    } else {
        (cell.width, cell.height)
    };
    let thick = thickness(arms[0].max(arms[1]), cell);
    let across = edge(other_size, thick, 0);
    for index in 0..count {
        let (from, to) = (size * index / count, size * (index + 1) / count);
        let gap = ((to - from) / 3).max(1).min(to - from - 1);
        put(bar(vertical, (from, to - gap), (across, across + thick)));
    }
}

/// The rounded corners U+256D to U+2570.
#[allow(clippy::cast_precision_loss)]
fn arc(code: u32, cell: Cell, mut put: impl FnMut(Part)) {
    let (down, right) = match code {
        0x256d => (true, true),
        0x256e => (true, false),
        0x256f => (false, false),
        _ => (false, true),
    };
    let (x, y) = (
        edge(cell.width, cell.light, 0),
        edge(cell.height, cell.light, 0),
    );
    let radius = (cell.width / 2).min(cell.height / 2);
    let (to_x, to_y) = (
        if right {
            x + radius
        } else {
            x - radius + cell.light
        },
        if down {
            y + radius
        } else {
            y - radius + cell.light
        },
    );
    let beside = if right { (to_x, cell.width) } else { (0, to_x) };
    let beyond = if down { (to_y, cell.height) } else { (0, to_y) };
    if beside.0 < beside.1 {
        put(bar(false, beside, (y, y + cell.light)));
    }
    if beyond.0 < beyond.1 {
        put(bar(true, beyond, (x, x + cell.light)));
    }
    // Through the middle of the lines' thickness.
    let half = cell.light as f32 / 2.0;
    let corner = (x as f32 + half, y as f32 + half);
    put(Part::Bent([
        (corner.0, to_y as f32),
        corner,
        (to_x as f32, corner.1),
    ]));
}

fn block(code: u32, cell: Cell, mut put: impl FnMut(Part)) {
    let Cell { width, height, .. } = cell;
    let eighths = |size: i32, count: u32| (size * count.cast_signed() + 4) / 8;
    let mut rect = |left, top, right, bottom| {
        put(Part::Rect {
            left,
            top,
            right,
            bottom,
        });
    };
    match code {
        0x2580 => rect(0, 0, width, eighths(height, 4)),
        0x2581..=0x2588 => rect(0, eighths(height, 0x2588 - code), width, height),
        0x2589..=0x258f => rect(0, 0, eighths(width, 0x2590 - code), height),
        0x2590 => rect(eighths(width, 4), 0, width, height),
        0x2594 => rect(0, 0, width, eighths(height, 1)),
        0x2595 => rect(eighths(width, 7), 0, width, height),
        0x2596..=0x259f => {
            let (x, y) = (eighths(width, 4), eighths(height, 4));
            let quarters = QUARTERS[(code - 0x2596) as usize];
            for (bit, (left, top, right, bottom)) in [
                (0, 0, x, y),
                (x, 0, width, y),
                (0, y, x, height),
                (x, y, width, height),
            ]
            .into_iter()
            .enumerate()
            {
                if quarters & (1 << bit) != 0 {
                    rect(left, top, right, bottom);
                }
            }
        }
        // U+2591 to U+2593: a quarter, a half, three quarters.
        0x2591 => put(Part::Shade(0.25)),
        0x2592 => put(Part::Shade(0.5)),
        _ => put(Part::Shade(0.75)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Cell = Cell {
        width: 7,
        height: 7,
        light: 1,
    };

    /// Rows of characters as the pixels their rectangles fill.
    fn picture(rows: &[&str], cell: Cell) -> Vec<String> {
        let (width, height) = (cell.width as usize, cell.height as usize);
        let across = rows[0].chars().count() * width;
        let mut pixels = vec![vec!['.'; across]; rows.len() * height];
        for (row, text) in rows.iter().enumerate() {
            for (column, c) in text.chars().enumerate() {
                draw(c, cell, |part| {
                    if let Part::Rect {
                        left,
                        top,
                        right,
                        bottom,
                    } = part
                    {
                        for line in &mut pixels[row * height..][top as usize..bottom as usize] {
                            line[column * width..][left as usize..right as usize].fill('#');
                        }
                    }
                });
            }
        }
        pixels
            .into_iter()
            .map(|line| line.into_iter().collect())
            .collect()
    }

    #[test]
    fn double_lines_go_around_each_other() {
        assert_eq!(
            picture(&["╔╦╗", "╠╬╣", "╚╩╝"], CELL),
            [
                ".....................",
                ".....................",
                "..#################..",
                "..#...............#..",
                "..#.######.######.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.######.######.#..",
                "..#...............#..",
                "..#.######.######.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.#....#.#....#.#..",
                "..#.######.######.#..",
                "..#...............#..",
                "..#################..",
                ".....................",
                ".....................",
            ]
        );
    }

    #[test]
    fn single_and_heavy_lines_join() {
        assert_eq!(
            picture(&["┌╥┒", "╞╪╡", "└┸┛"], CELL),
            [
                ".....................",
                ".....................",
                ".....................",
                "...###############...",
                "...#.....#.#....##...",
                "...#.....#.#....##...",
                "...#.....#.#....##...",
                "...#......#......#...",
                "...#......#......#...",
                "...###############...",
                "...#......#......#...",
                "...###############...",
                "...#......#......#...",
                "...#......#......#...",
                "...#.....##.....##...",
                "...#.....##.....##...",
                "...#.....##...####...",
                "...###############...",
                ".....................",
                ".....................",
                ".....................",
            ]
        );
    }

    #[test]
    fn every_line_and_block_stays_in_its_cell_and_meets_the_next() {
        for (width, height, light) in [(5, 9, 1), (7, 16, 1), (8, 17, 1), (15, 32, 2), (22, 47, 3)]
        {
            let cell = Cell {
                width,
                height,
                light,
            };
            for c in ('\u{2500}'..='\u{259f}').chain('\u{e0b0}'..='\u{e0b3}') {
                assert!(is_shape(c));
                let mut parts = 0;
                draw(c, cell, |part| {
                    parts += 1;
                    if let Part::Rect {
                        left,
                        top,
                        right,
                        bottom,
                    } = part
                    {
                        let inside = 0 <= left && left < right && right <= width;
                        assert!(inside, "{c} {cell:?} {part:?}");
                        let inside = 0 <= top && top < bottom && bottom <= height;
                        assert!(inside, "{c} {cell:?} {part:?}");
                    }
                });
                assert!(parts > 0, "{c} {cell:?}");
            }
        }
    }
}
