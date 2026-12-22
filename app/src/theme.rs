//! Islands Dark / Islands Light, with the values of the original design tokens
//! (`design/tokens.css`). Colours are 0xRRGGBBAA.

use ide_language::SyntaxHighlightKind as K;

/// Every token is kept, even those no native view paints yet, so themes stay complete.
#[allow(dead_code)]
/// Windows "app mode" (Settings > Personalization > Colors); the macOS appearance on a Mac.
#[cfg(any(windows, target_os = "macos"))]
pub fn system_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut v = 1u32;
    let mut len = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len)) };
    r.is_ok() && v == 0
}

#[cfg(not(any(windows, target_os = "macos")))]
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
    pub tab_border_inactive: u32,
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
    pub syn: [u32; K::ALL.len()],
}

impl Theme {
    pub fn syntax(&self, k: K) -> u32 {
        self.syn[k as usize]
    }

    pub const DARK: Theme = Theme {
        dark: true,
        input_bg: 0x191a1cff,
        button_bg: 0x26282cff,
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
        tab_border_inactive: 0x40434aff,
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
        indent_guide: 0x323438ff,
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
            0xb3ae60ff, // Attribute
            0xbcbec4ff, // Macro
            0xbcbec4ff, // Label
            0xd5b778ff, // Tag
            0xbcbec4ff, // Operator
            0xbcbec4ff, // Punctuation
            0xbcbec4ff, // Parameter
            0xc57633ff, // Command
            0x67a37cff, // DocTag
            0xabadb3ff, // DocTagValue
            0x68a67eff, // DocMarkup
            0x5f826bff, // Docstring
            0xaa4926ff, // KeywordArgument
            0xb200b2ff, // Predefined
            0xa5c261ff, // PrefixedString
            0x548af7ff, // Link
            0xcf8e6dff, // Heading
            0xf75464ff, // Invalid
            0x6f737aff, // Unused
        ],
    };

    pub const LIGHT: Theme = Theme {
        dark: false,
        input_bg: 0xffffffff,
        button_bg: 0xffffffff,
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
        tab_border_inactive: 0xd1d3d9ff,
        tab_hover: 0x00000012,
        scrollbar_thumb: 0x00000033,
        scrollbar_thumb_hover: 0x00000080,
        fg_editor: 0x080808ff,
        caret: 0x000000ff,
        line_number: 0xaeb3c2ff,
        line_number_current: 0x767a8aff,
        current_line: 0xf5f8feff,
        selection: 0xa6d2ffff,
        selection_inactive: 0xc9e3ffff,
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
            0x174ad4ff, // Macro
            0x080808ff, // Label
            0x0033b3ff, // Tag
            0x080808ff, // Operator
            0x080808ff, // Punctuation
            0x080808ff, // Parameter
            0x0073bfff, // Command
            0x8c8c8cff, // DocTag
            0x3d3d3dff, // DocTagValue
            0x8c8c8cff, // DocMarkup
            0x067d17ff, // Docstring
            0x660099ff, // KeywordArgument
            0xb200b2ff, // Predefined
            0x067d17ff, // PrefixedString
            0x006dccff, // Link
            0x871094ff, // Heading
            0xf50000ff, // Invalid
            0x8c8c8cff, // Unused
        ],
    };

    pub const HIGH_CONTRAST: Theme = Theme {
        dark: true,
        input_bg: 0x000000ff,
        button_bg: 0x1c1e22ff,
        frame: 0x1a1b1eff,
        island: 0x000000ff,
        elev: 0x0e0f11ff,
        popup: 0x111214ff,
        border: 0x45474dff,
        border_popup: 0x55585fff,
        fg: 0xe3e4e8ff,
        fg_strong: 0xffffffff,
        fg_secondary: 0xccced3ff,
        fg_muted: 0xb6b8beff,
        fg_faint: 0x8b8e95ff,
        accent: 0x8fb3ffff,
        tree_selected: 0x1f3a73ff,
        tree_selected_inactive: 0x33353bff,
        tree_hover: 0xffffff1a,
        toolbar_hover: 0xffffff24,
        toolbar_pressed: 0xffffff38,
        stripe_selected: 0xffffff38,
        tab_selected: 0x1f3a73ff,
        tab_selected_inactive: 0x26282cff,
        tab_border_inactive: 0x6f737aff,
        tab_hover: 0xffffff24,
        scrollbar_thumb: 0xffffff4d,
        scrollbar_thumb_hover: 0xffffff80,
        fg_editor: 0xe3e4e8ff,
        caret: 0xffffffff,
        line_number: 0x8b8e95ff,
        line_number_current: 0xe3e4e8ff,
        current_line: 0x131418ff,
        selection: 0x2a5bb8ff,
        selection_inactive: 0x1f3f7aff,
        search_result: 0x146a7dff,
        matched_brace: 0x55585fff,
        indent_guide: 0x45474dff,
        danger: 0xff9b9fff,
        warning: 0xf2c55cff,
        success: 0x8ec39dff,
        link: 0xa7c5ffff,
        vcs_modified: 0x92c3ffff,
        tooltip: 0x24262bff,
        close_hover: 0xc42b1cff,
        syn: [
            0xe8a885ff, // Keyword
            0x8ccc94ff, // String
            0xe8a885ff, // StringSpecial
            0xe8a885ff, // Escape
            0x6ad8e6ff, // Regexp
            0xe0a0d6ff, // Atom
            0x4fd0dcff, // Number
            0xe0a0d6ff, // Constant
            0xa5a9b0ff, // Comment
            0x8fb89cff, // DocComment
            0x7cc0ffff, // Function
            0xe3e4e8ff, // FunctionCall
            0xb0b0f0ff, // Builtin
            0xe3e4e8ff, // Type
            0xe3e4e8ff, // Namespace
            0xe3e4e8ff, // Variable
            0xd08ac8ff, // SelfVariable
            0xe0a0d6ff, // Property
            0xd6d17aff, // Attribute
            0xe3e4e8ff, // Macro
            0xe3e4e8ff, // Label
            0xecd39aff, // Tag
            0xe3e4e8ff, // Operator
            0xe3e4e8ff, // Punctuation
            0xe3e4e8ff, // Parameter
            0xc57633ff, // Command
            0x8fcca3ff, // DocTag
            0xd2d4d9ff, // DocTagValue
            0x90c9a3ff, // DocMarkup
            0x8fb89cff, // Docstring
            0xe0805cff, // KeywordArgument
            0xf080f0ff, // Predefined
            0x8ccc94ff, // PrefixedString
            0x8fb3ffff, // Link
            0xe8a885ff, // Heading
            0xff8a95ff, // Invalid
            0x8b8e95ff, // Unused
        ],
    };

    pub const SOLARIZED_LIGHT: Theme = Theme {
        dark: false,
        input_bg: 0xfdf6e3ff,
        button_bg: 0xfdf6e3ff,
        frame: 0xeee8d5ff,
        island: 0xfdf6e3ff,
        elev: 0xeee8d5ff,
        popup: 0xfdf6e3ff,
        border: 0xeee8d5ff,
        border_popup: 0xeee8d5ff,
        fg: 0x657b83ff,
        fg_strong: 0x657b83ff,
        fg_secondary: 0x657b83ff,
        fg_muted: 0x657b83ff,
        fg_faint: 0x657b83ff,
        accent: 0x268bd2ff,
        tree_selected: 0xc2d3d4ff,
        tree_selected_inactive: 0xe4ddc8ff,
        tree_hover: 0xe4ddc8ff,
        toolbar_hover: 0xe4ddc8ff,
        toolbar_pressed: 0xc2d3d4ff,
        stripe_selected: 0xc2d3d4ff,
        tab_selected: 0xc2d3d4ff,
        tab_selected_inactive: 0xeee8d5ff,
        tab_border_inactive: 0xeee8d5ff,
        tab_hover: 0xe4ddc8ff,
        scrollbar_thumb: 0x657b833d,
        scrollbar_thumb_hover: 0x657b836b,
        fg_editor: 0x657b83ff,
        caret: 0x268bd2ff,
        line_number: 0x657b83ff,
        line_number_current: 0x657b83ff,
        current_line: 0xeee8d5ff,
        selection: 0xeee8d5ff,
        selection_inactive: 0xeee8d5ff,
        search_result: 0xeddeb1ff,
        matched_brace: 0xc2d3d4ff,
        indent_guide: 0xeee8d5ff,
        danger: 0xdc322fff,
        warning: 0xb58900ff,
        success: 0x859900ff,
        link: 0x268bd2ff,
        vcs_modified: 0x268bd2ff,
        tooltip: 0xfdf6e3ff,
        close_hover: 0xc42b1cff,
        syn: [
            0x859900ff, // Keyword
            0x2aa198ff, // String
            0xdc322fff, // StringSpecial
            0xdc322fff, // Escape
            0x2aa198ff, // Regexp
            0x2aa198ff, // Atom
            0x2aa198ff, // Number
            0x2aa198ff, // Constant
            0x93a1a1ff, // Comment
            0x93a1a1ff, // DocComment
            0x268bd2ff, // Function
            0x268bd2ff, // FunctionCall
            0x2aa198ff, // Builtin
            0xb58900ff, // Type
            0x657b83ff, // Namespace
            0x268bd2ff, // Variable
            0xdc322fff, // SelfVariable
            0x268bd2ff, // Property
            0xcb4b16ff, // Attribute
            0xcb4b16ff, // Macro
            0x268bd2ff, // Label
            0x268bd2ff, // Tag
            0x657b83ff, // Operator
            0x657b83ff, // Punctuation
            0x657b83ff, // Parameter
            0x268bd2ff, // Command
            0x859900ff, // DocTag
            0x268bd2ff, // DocTagValue
            0x93a1a1ff, // DocMarkup
            0x2aa198ff, // Docstring
            0xdc322fff, // KeywordArgument
            0x2aa198ff, // Predefined
            0x2aa198ff, // PrefixedString
            0x268bd2ff, // Link
            0x268bd2ff, // Heading
            0xdc322fff, // Invalid
            0x657b83ff, // Unused
        ],
    };

    pub const SOLARIZED_DARK: Theme = Theme {
        dark: true,
        input_bg: 0x002b36ff,
        button_bg: 0x002b36ff,
        frame: 0x073642ff,
        island: 0x002b36ff,
        elev: 0x073642ff,
        popup: 0x073642ff,
        border: 0x073642ff,
        border_popup: 0x073642ff,
        fg: 0x839496ff,
        fg_strong: 0x839496ff,
        fg_secondary: 0x839496ff,
        fg_muted: 0x839496ff,
        fg_faint: 0x839496ff,
        accent: 0x268bd2ff,
        tree_selected: 0x10506dff,
        tree_selected_inactive: 0x0b4053ff,
        tree_hover: 0x0b4053ff,
        toolbar_hover: 0x0b4053ff,
        toolbar_pressed: 0x10506dff,
        stripe_selected: 0x10506dff,
        tab_selected: 0x10506dff,
        tab_selected_inactive: 0x073642ff,
        tab_border_inactive: 0x073642ff,
        tab_hover: 0x0b4053ff,
        scrollbar_thumb: 0x8394963d,
        scrollbar_thumb_hover: 0x8394966b,
        fg_editor: 0x839496ff,
        caret: 0x268bd2ff,
        line_number: 0x839496ff,
        line_number_current: 0x839496ff,
        current_line: 0x073642ff,
        selection: 0x073642ff,
        selection_inactive: 0x073642ff,
        search_result: 0x28402aff,
        matched_brace: 0x10506dff,
        indent_guide: 0x073642ff,
        danger: 0xdc322fff,
        warning: 0xb58900ff,
        success: 0x859900ff,
        link: 0x268bd2ff,
        vcs_modified: 0x268bd2ff,
        tooltip: 0x073642ff,
        close_hover: 0xc42b1cff,
        syn: [
            0x859900ff, // Keyword
            0x2aa198ff, // String
            0xdc322fff, // StringSpecial
            0xdc322fff, // Escape
            0x2aa198ff, // Regexp
            0x2aa198ff, // Atom
            0x2aa198ff, // Number
            0x2aa198ff, // Constant
            0x586e75ff, // Comment
            0x586e75ff, // DocComment
            0x268bd2ff, // Function
            0x268bd2ff, // FunctionCall
            0x2aa198ff, // Builtin
            0xb58900ff, // Type
            0x839496ff, // Namespace
            0x268bd2ff, // Variable
            0xdc322fff, // SelfVariable
            0x268bd2ff, // Property
            0xcb4b16ff, // Attribute
            0xcb4b16ff, // Macro
            0x268bd2ff, // Label
            0x268bd2ff, // Tag
            0x839496ff, // Operator
            0x839496ff, // Punctuation
            0x839496ff, // Parameter
            0x268bd2ff, // Command
            0x859900ff, // DocTag
            0x268bd2ff, // DocTagValue
            0x586e75ff, // DocMarkup
            0x2aa198ff, // Docstring
            0xdc322fff, // KeywordArgument
            0x2aa198ff, // Predefined
            0x2aa198ff, // PrefixedString
            0x268bd2ff, // Link
            0x268bd2ff, // Heading
            0xdc322fff, // Invalid
            0x839496ff, // Unused
        ],
    };

    /// Built-in themes by setting id, in the order of OpenIDEA's Theme menu (`BUILTIN_THEMES`).
    pub const BUILTIN: [(&'static str, &'static str); 5] = [
        ("light", "Islands Light"),
        ("dark", "Islands Dark"),
        ("dark-hc", "High Contrast"),
        ("solarized-light", "Solarized Light"),
        ("solarized-dark", "Solarized Dark"),
    ];

    /// The theme a `theme` setting names; "system" (and anything unknown) follows Windows.
    pub fn by_id(id: &str) -> Theme {
        match id {
            "light" => Self::LIGHT,
            "dark" => Self::DARK,
            "dark-hc" => Self::HIGH_CONTRAST,
            "solarized-light" => Self::SOLARIZED_LIGHT,
            "solarized-dark" => Self::SOLARIZED_DARK,
            "system" => if system_dark() { Self::DARK } else { Self::LIGHT },
            _ => Self::LIGHT,
        }
    }
}
