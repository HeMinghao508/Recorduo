//! Semantic descriptions consumed by the host accessibility bridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Button,
    Switch,
    Choice,
    Slider,
    MenuItem,
    Status,
    Surface,
    Text,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub name: String,
    pub kind: Kind,
}
