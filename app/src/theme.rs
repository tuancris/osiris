//! Islands Dark / Islands Light, with the values of the original design tokens
//! (`design/tokens.css`). Colours are 0xRRGGBBAA.

use ide_language::SyntaxHighlightKind as K;

/// Every token is kept, even those no native view paints yet, so themes stay complete.
#[allow(dead_code)]
/// Windows "app mode" (Settings > Personalization > Colors).
#[cfg(windows)]
pub fn system_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut v = 1u32;
    let mut len = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len)) };
    r.is_ok() && v == 0
}

#[cfg(not(windows))]
pub fn system_dark() -> bool {
    false
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub input_bg:u32,
    pub button_bg:u32,
    pub dark: bool,
    pub frame: u32,
    pub island: u32,
    pub elev: u32,
    pub popup: u32,
    pub border: u32,
    pub border_popup: u32,
    pub fg: u32,
    pub fg_strong: u32,
    pub fg_secondary: u32,
    pub fg_muted: u32,
    pub fg_faint: u32,
    pub accent: u32,
    pub tree_selected: u32,
    pub tree_selected_inactive: u32,
    pub tree_hover: u32,
    pub toolbar_hover: u32,
    pub toolbar_pressed: u32,
    pub stripe_selected: u32,
    pub tab_selected: u32,
    pub tab_selected_inactive: u32,
    pub tab_hover: u32,
    pub scrollbar_thumb: u32,
    pub scrollbar_thumb_hover: u32,
    pub fg_editor: u32,
    pub caret: u32,
    pub line_number: u32,
    pub line_number_current: u32,
    pub current_line: u32,
    pub selection: u32,
    pub selection_inactive: u32,
    pub search_result: u32,
    pub matched_brace: u32,
    pub indent_guide: u32,
    pub danger: u32,
    pub warning: u32,
    pub success: u32,
    pub link: u32,
    pub vcs_modified: u32,
    pub tooltip: u32,
    pub close_hover: u32,
    pub syn: [u32; 26],
}

impl Theme {
    pub fn syntax(&self, k: K) -> u32 {
        self.syn[k as usize]
    }

    pub const DARK: Theme = Theme {
        dark: true,
        input_bg:0x1e1f22ff, button_bg:0x2b2d30ff,
        frame: 0x26282cff,
        island: 0x191a1cff,
        elev: 0x212326ff,
        popup: 0x26282cff,
        border: 0x26282cff,
        border_popup: 0x33353bff,
        fg: 0xd1d3d9ff,
        fg_strong: 0xdfe1e5ff,
        fg_secondary: 0x9fa2a8ff,
        fg_muted: 0x8c8f95ff,
        fg_faint: 0x5f6269ff,
        accent: 0x3871e1ff,
        tree_selected: 0x2a4371ff,
        tree_selected_inactive: 0x33353bff,
        tree_hover: 0xffffff10,
        toolbar_hover: 0xffffff17,
        toolbar_pressed: 0xffffff29,
        stripe_selected: 0xffffff29,
        tab_selected: 0x233558ff,
        tab_selected_inactive: 0x26282cff,
        tab_hover: 0xffffff17,
        scrollbar_thumb: 0xffffff33,
        scrollbar_thumb_hover: 0xffffff59,
        fg_editor: 0xbcbec4ff,
        caret: 0xced0d6ff,
        line_number: 0x4b5059ff,
        line_number_current: 0xa1a3abff,
        current_line: 0x1f2024ff,
        selection: 0x214283ff,
        selection_inactive: 0x1d3460ff,
        search_result: 0x114957ff,
        matched_brace: 0x43454aff,
        indent_guide: 0x2b2d30ff,
        danger: 0xf57e84ff,
        warning: 0xd59637ff,
        success: 0x6db083ff,
        link: 0x71a1feff,
        vcs_modified: 0x70aeffff,
        tooltip: 0x33353bff,
        close_hover: 0xc42b1cff,
        syn: [
            0xcf8e6dff, // Keyword
            0x6aab73ff, // String
            0xcf8e6dff, // StringSpecial
            0xcf8e6dff, // Escape
            0x42c3d4ff, // Regexp
            0xc77dbbff, // Atom
            0x2aacb8ff, // Number
            0xc77dbbff, // Constant
            0x7a7e85ff, // Comment
            0x5f826bff, // DocComment
            0x56a8f5ff, // Function
            0xbcbec4ff, // FunctionCall
            0x8888c6ff, // Builtin
            0xbcbec4ff, // Type
            0xbcbec4ff, // Namespace
            0xbcbec4ff, // Variable
            0x94558dff, // SelfVariable
            0xc77dbbff, // Property
            0xb3ae60ff, // Attribute (decorators)
            0xb3ae60ff, // Macro
            0xbcbec4ff, // Label
            0xd5b778ff, // Tag
            0xbcbec4ff, // Operator
            0xbcbec4ff, // Punctuation
            0xbcbec4ff, // Parameter
            0xc57633ff, // Command
        ],
    };

    pub const LIGHT: Theme = Theme {
        dark: false,
        input_bg:0xffffffff, button_bg:0xffffffff,
        frame: 0xe9eaeeff,
        island: 0xffffffff,
        elev: 0xf7f8f9ff,
        popup: 0xffffffff,
        border: 0xe9eaeeff,
        border_popup: 0xd1d3d9ff,
        fg: 0x000000ff,
        fg_strong: 0x000000ff,
        fg_secondary: 0x5f6269ff,
        fg_muted: 0x6c707eff,
        fg_faint: 0x9fa2a8ff,
        accent: 0x3871e1ff,
        tree_selected: 0xd0dffeff,
        tree_selected_inactive: 0xe9eaeeff,
        tree_hover: 0x00000008,
        toolbar_hover: 0x00000012,
        toolbar_pressed: 0x00000020,
        stripe_selected: 0x00000020,
        tab_selected: 0xe3ebfeff,
        tab_selected_inactive: 0xe9eaeeff,
        tab_hover: 0x00000012,
        scrollbar_thumb: 0x00000033,
        scrollbar_thumb_hover: 0x00000080,
        fg_editor: 0x080808ff,
        caret: 0x000000ff,
        line_number: 0xaeb3c2ff,
        line_number_current: 0x767a8aff,
        current_line: 0xf5f8feff,
        selection: 0xa6d2ffff,
        selection_inactive: 0xd5d5d5ff,
        search_result: 0xfcd47eff,
        matched_brace: 0x93d9d9ff,
        indent_guide: 0xebecf0ff,
        danger: 0xc54e58ff,
        warning: 0xa56906ff,
        success: 0x338555ff,
        link: 0x2f5eb9ff,
        vcs_modified: 0x0033b3ff,
        tooltip: 0xffffffff,
        close_hover: 0xc42b1cff,
        syn: [
            0x0033b3ff, // Keyword
            0x067d17ff, // String
            0x0037a6ff, // StringSpecial
            0x0037a6ff, // Escape
            0x264effff, // Regexp
            0x871094ff, // Atom
            0x1750ebff, // Number
            0x871094ff, // Constant
            0x8c8c8cff, // Comment
            0x8c8c8cff, // DocComment
            0x00627aff, // Function
            0x080808ff, // FunctionCall
            0x000080ff, // Builtin
            0x000000ff, // Type
            0x080808ff, // Namespace
            0x080808ff, // Variable
            0x94558dff, // SelfVariable
            0x871094ff, // Property
            0x9e880dff, // Attribute
            0x9e880dff, // Macro
            0x080808ff, // Label
            0x0033b3ff, // Tag
            0x080808ff, // Operator
            0x080808ff, // Punctuation
            0x080808ff, // Parameter
            0x0073bfff, // Command
        ],
    };
}
