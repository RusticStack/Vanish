//! What a program's output does to the emulator, and where that is not left to the emulator.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, LineClearMode,
    Mode, NamedPrivateMode, PrivateMode, Rgb, StandardCharset, TabulationClearMode,
};

/// Passes everything on but titles, the bell, the clipboard and kitty's keyboard modes, which
/// the app does not use.
pub(super) struct Program<'a, T> {
    pub term: &'a mut Term<T>,
    /// The program asked for the history to go.
    pub cleared: bool,
}

macro_rules! pass_on {
    ($($name:ident($($argument:ident: $of:ty),*);)*) => {
        $(fn $name(&mut self $(, $argument: $of)*) {
            self.term.$name($($argument),*);
        })*
    };
}

impl<T: EventListener> Handler for Program<'_, T> {
    fn clear_screen(&mut self, mode: ClearMode) {
        match mode {
            // The emulator would keep what was on the screen as history. Programs that draw
            // themselves anew this way would fill it with their old frames.
            ClearMode::All => self.term.grid_mut().reset_region(..),
            ClearMode::Saved => {
                self.cleared = true;
                self.term.clear_screen(mode);
            }
            _ => self.term.clear_screen(mode),
        }
    }

    fn reset_state(&mut self) {
        self.cleared = true;
        self.term.reset_state();
    }

    fn decaln(&mut self) {
        self.term.decaln();
        self.term.goto(0, 0);
    }

    // The columns are the view's. The emulator would keep them too, but clear the screen.
    fn set_private_mode(&mut self, mode: PrivateMode) {
        if mode != PrivateMode::Named(NamedPrivateMode::ColumnMode) {
            self.term.set_private_mode(mode);
        }
    }

    fn unset_private_mode(&mut self, mode: PrivateMode) {
        if mode != PrivateMode::Named(NamedPrivateMode::ColumnMode) {
            self.term.unset_private_mode(mode);
        }
    }

    pass_on! {
        input(c: char);
        goto(line: i32, column: usize);
        goto_line(line: i32);
        goto_col(column: usize);
        insert_blank(count: usize);
        move_up(rows: usize);
        move_down(rows: usize);
        move_forward(columns: usize);
        move_backward(columns: usize);
        move_down_and_cr(rows: usize);
        move_up_and_cr(rows: usize);
        identify_terminal(intermediate: Option<char>);
        device_status(kind: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(rows: usize);
        scroll_down(rows: usize);
        insert_blank_lines(rows: usize);
        delete_lines(rows: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: LineClearMode);
        clear_tabs(mode: TabulationClearMode);
        reverse_index();
        terminal_attribute(attribute: Attr);
        set_mode(mode: Mode);
        unset_mode(mode: Mode);
        report_mode(mode: Mode);
        report_private_mode(mode: PrivateMode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(index: CharsetIndex);
        configure_charset(index: CharsetIndex, charset: StandardCharset);
        set_color(index: usize, color: Rgb);
        dynamic_color_sequence(prefix: String, index: usize, terminator: &str);
        reset_color(index: usize);
        text_area_size_pixels();
        text_area_size_chars();
        set_hyperlink(link: Option<Hyperlink>);
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
    }
}
