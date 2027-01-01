use super::Ui;
pub(super) use macstyle_ui_native::Wheel;

impl Ui {
    pub(super) fn stop_scrolling(&mut self) {
        self.lobby.wheel.stop();
        self.screen.left.wheel.stop();
        self.screen.right.wheel.stop();
    }
}

