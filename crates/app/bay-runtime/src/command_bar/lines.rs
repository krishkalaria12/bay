//! How much of the command bar's list shows at once.

/// A line of the list: a section's title, or a row, and how tall it is.
#[derive(Clone, Copy, Debug)]
pub enum Line {
    Title(f32),
    Row(f32),
}

impl Line {
    pub fn height(&self) -> f32 {
        let (Self::Title(height) | Self::Row(height)) = self;
        *height
    }
}

/// How much of `room` the list takes, so that it ends after a row: never through one, nor on a title.
pub fn whole_lines(lines: &[Line], room: f32) -> f32 {
    let mut end = 0.;
    let mut whole = 0.;
    for line in lines {
        end += line.height();
        if end > room {
            break;
        }
        if matches!(line, Line::Row(_)) {
            whole = end;
        }
    }
    // Room for less than one row shows what it can.
    if whole > 0. {
        whole
    } else {
        end.min(room.max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_ends_after_a_row() {
        let (title, row) = (Line::Title(30.), Line::Row(40.));
        assert_eq!(whole_lines(&[], 300.), 0.);
        assert_eq!(whole_lines(&[row, row], 300.), 80.);
        assert_eq!(whole_lines(&[row, row, row], 100.), 80.);
        let titled = [title, row, row, title, row];
        assert_eq!(whole_lines(&titled, 180.), 180.);
        assert_eq!(whole_lines(&titled, 150.), 110., "not on a title");
        assert_eq!(whole_lines(&titled, 60.), 60., "less than a row's room");
    }
}
