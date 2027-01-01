//! The window owns the tree. COM callbacks never borrow Ui, run commands, or
//! hold the snapshot lock while calling the window procedure or UI Automation.
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Hit, R, Ui, navigation::project_path, tr};
use std::{
    cell::RefCell,
    ptr::null_mut,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, HWND, LPARAM, WPARAM},
        System::{
            Com::SAFEARRAY,
            Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::*,
    },
    core::{Error, HRESULT, IUnknown, Result, implement},
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::GetFocus,
        WindowsAndMessaging::{GetClientRect, IsIconic, PostMessageW},
    },
};

#[cfg(test)]
mod tests;
mod patterns;
use patterns::Action;
pub(crate) const ROOT_ID: i32 = UiaRootObjectId;
pub(crate) const FOCUS: u32 = 0x8007;
pub(crate) const SET_RANGE:u32=0x8008;
pub(crate) use macstyle_ui_native::access::{Kind,Label};
pub(super) fn label(id: &str, s: &str, tip: &str, kind: Kind, lang: super::Locale) -> Option<Box<Label>> {
    // Paths and decoder errors are data, never bilingual resource keys.
    if (id=="export_detail"||id.starts_with("recent:")||id.starts_with("more:"))&&!s.is_empty(){
        return Some(Box::new(Label{name:s.chars().take(256).collect(),kind}))
    }
    let s = match id {
        "min" => "最小化|Minimize",
        "stage"=>"预览区域|Preview area",
        "scrub"=>"时间线位置|Timeline position",
        "response_curve"=>"缩放响应曲线|Zoom response",
        "settings" => "设置|Settings",
        "feedback" => "关于与反馈|About and feedback",
        "keys_dialog" => "键盘快捷键|Keyboard shortcuts",
        "page_prev" | "path_back" => "上一页|Previous page",
        "page_next" | "path_next" => "下一页|Next page",
        "expand_audio" => "展开或收起音频|Expand or collapse audio",
        "search_clear" => "清除搜索|Clear search",
        "undo" => "撤销|Undo", "redo"=>"重做|Redo",
        _ if id.starts_with("panel_close:")=>"关闭面板|Close panel",
        _ if id.starts_with("unbind:")=>"清除快捷键|Clear shortcut",
        _ if id.starts_with("recent_menu:")=>"工程菜单|Project menu",
        "max" => "最大化或还原|Maximize or restore",
        "close" | "dialog_close" => "关闭|Close",
        "slide:monitor" => "监听音量|Monitor volume",

        "slide:zoom_time" => "时间线缩放|Timeline zoom",
        "slide:pause:minimum" => "最短停顿|Minimum pause",
        "slide:pause:keep" => "保留间隔|Keep",
        "play" if matches!(s,"▶"|"\u{e768}") => "播放|Play",
        "suggest" => "自动运镜|Auto zoom",
        "play" => "暂停|Pause",
        "prev" => "上一帧|Previous frame",
        "next" => "下一帧|Next frame",
        _ => s,
    };
    let s = s.trim_start_matches(|c|matches!(c,'\u{e000}'..='\u{f8ff}'));
    let text = tr(s, lang).trim_end_matches('\u{e70d}').trim_start_matches(['▱', '⇧', '⊞', '＋', ' ']).trim_end_matches([' ','⌄']);
    let text = if text.chars().any(char::is_alphanumeric) {
        text
    } else {
        tip
    };
    if text.is_empty() {
        return None;
    }
    Some(Box::new(Label {
        name: text.chars().take(256).collect(),
        kind,
    }))
}
pub(super) fn focusable(h: &Hit) -> bool {
    h.r.2 > 0.
        && h.r.3 > 0.
        && !h.label.as_ref().is_some_and(|l|matches!(l.kind,Kind::Text|Kind::Status))
        && !matches!(
            h.id.as_str(),
            "" | "dismiss" | "dialog_title" | "feedback_status"
                | "menu_gap"
                | "preset_body"
                | "preset_backdrop"
                | "export_status" | "export_detail" | "export_summary" | "monitor_error"
                | "timeline_div"
                | "left_div"
                | "right_div"
                | "body" | "t_scroll" | "v_scroll" | "scrub_area" | "zoom_gap"
                | "hotspot_pick" | "crop_box" | "response_curve" | "hue" | "sat"
        )
        && !h.id.starts_with("scroll:")&&!h.id.starts_with("row_size:")&&!h.id.starts_with("source_info:")
}

// A UIA Invoke can arrive after a worker ends. Keep the task identity in
// the target so a queued cancellation can never stop the next generation.
#[derive(Clone,Copy,Default,PartialEq,Eq)]
enum Scope {
    #[default]
    Locked,
    Ready,
    Model { generation:u64, cancelling:bool },
    Speech { generation:u64 },
}
impl Scope {
    fn current(ui:&Ui)->Self {
        let progress=&ui.screen.progress;
        let generation=ui.screen.generation;
        if !ui.busy {
            if generation!=0 && progress["generation"]==generation
                && progress["op"].as_str().is_some_and(crate::speech::model_task) {
                return Self::Model{generation,cancelling:progress["cancelling"]==true}
            }
            return Self::Ready
        }
        if generation==0 || progress["generation"]!=generation || progress["cancelling"]==true
            || !ui.pop.dialog.is_empty() || !ui.pop.menu.is_empty() {return Self::Locked}
        match progress["op"].as_str(){
            Some("verify"|"download"|"recognize"|"duck"|"review"|"cut")=>
                Self::Speech{generation},
            _=>Self::Locked
        }
    }
    fn enabled(self,item:Option<&Item>)->bool{
        match self {
            Self::Ready=>true,
            Self::Locked=>false,
            Self::Model{cancelling,..}=>item.is_none_or(|i|i.id!="speech_model" && !i.id.starts_with("speech_set:")
                && !i.id.starts_with("speech:") && !(cancelling&&i.id=="cancel_speech")),
            Self::Speech{..}=>item.is_none_or(|i|i.label.kind==Kind::Button && i.id=="cancel_speech")
        }
    }
}
#[derive(Clone)]
struct Item {
    token: i32,
    id: String,
    label: Label,
    // Private identity only. Never expose the file path as the control name.
    project: Option<Box<str>>,
    checked: bool,
    range:Option<[f64;4]>,
    r: R,
}
#[derive(Default)]
struct State {
    hwnd: isize,
    dpi: f32,
    focus: i32,
    scope: Scope,
    last: i32,
    items: Vec<Item>,
}
impl State {
    fn update(&mut self, hits: &[Hit], dpi: f32, scope: Scope, focused: &str) -> bool {
        let mut reordered = false;
        let mut prev = std::mem::take(&mut self.items);
        // Draw order usually stays identical, so the next match is at the end.
        prev.reverse();
        self.items.reserve(prev.len());
        self.focus = 0;
        self.dpi = dpi;
        if self.scope!=scope {
            prev.retain(|i|i.id!="cancel_speech");
        }
        self.scope=scope;
        // Presets keep the background around for outside clicks only.
        let start = hits
            .iter()
            .rposition(|h| matches!(h.id.as_str(), "preset_body" | "dismiss"))
            .map_or(0, |k| k + 1);
        for h in hits[start..]
            .iter()
            .filter(|h|h.label.as_ref().is_some_and(|l|matches!(l.kind,Kind::Status|Kind::Text)||focusable(h)))
            .take(2048)
        {
            let Some(label) = h.label.as_deref() else { continue };
            let project = project_path(hits, h);
            let mut item = if let Some(k) = prev.iter().rposition(|old|
                old.id == h.id && old.label == *label && old.project.as_deref() == project)
            {
                reordered |= k + 1 != prev.len();
                prev.swap_remove(k)
            } else {
                let Some(token) = self.last.checked_add(1) else {
                    break;
                };
                self.last = token;
                Item {
                    token,
                    id: h.id.clone(),
                    r: h.r,
                    label: label.clone(),
                    project: project.map(Box::<str>::from),
                    checked:false,range:None,
                }
            };
            item.r = h.r;
            item.range=if label.kind!=Kind::Slider{None}
                else if h.id.starts_with("dial:"){h.meta.as_f64().map(|v|[0.,360.,1.,v])}
                else{serde_json::from_value::<[f64;4]>(h.meta.clone()).ok()}
                .filter(|a|a[1]>a[0]&&a.iter().all(|x|x.is_finite()));
            item.checked=match label.kind{
                Kind::Switch=>h.meta==false,
                Kind::Choice=>h.checked,
                _=>false
            };
            if h.id == focused {
                self.focus = item.token
            }
            self.items.push(item);
        }
        reordered
    }
}
#[cfg(test)]
#[test]
fn history_tokens_follow_sorted_rows_and_reject_same_name_replacement() {
    let hit=|index:usize, card:bool| {
        let (prefix,kind)=if card{("recent",Kind::Choice)}else{("more",Kind::Button)};
        let id=format!("{prefix}:{index}");
        Hit{r:R(0.,0.,32.,32.),label:label(&id,"同名|项目","",kind,true.into()),id,
            meta:serde_json::json!(index),checked:false,
            tip:if card{format!("{index}/demo.recorduo")}else{"Manage".into()}}
    };
    let mut hits=[hit(0,true),hit(0,false),hit(1,true),hit(1,false)];
    let mut state=State::default();
    state.update(&hits,1.,Scope::Ready,"more:0");
    let card=state.items[0].token;
    let menu=state.focus;
    hits.rotate_left(2);
    assert!(state.update(&hits,1.,Scope::Ready,"more:0"));
    assert_eq!(state.items[2].token,card);
    assert_eq!(state.focus,menu);
    assert_eq!(state.items[2].label.name,"同名|项目");
    assert!(!state.update(&hits,1.,Scope::Ready,"more:0"));
    hits[2].tip="another/demo.recorduo".into();
    state.update(&hits,1.,Scope::Ready,"more:0");
    assert_ne!(state.items[2].token,card);
    assert_ne!(state.focus,menu);
}

#[derive(Clone)]
struct Node {
    tree: Arc<Mutex<State>>,
    token: i32,
}
struct Session {
    node: Node,
    root: IRawElementProviderSimple,
}
thread_local! {static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};}
pub(crate) fn listening() -> bool {
    SESSION.with_borrow(|s| s.is_some())
}
pub(crate) fn provide(hwnd: super::HWND, w: usize, l: isize) -> isize {
    let root = SESSION.with_borrow_mut(|s| {
        s.get_or_insert_with(|| {
            let node = Node {
                tree: Arc::new(Mutex::new(State {
                    hwnd: hwnd as isize,
                    ..Default::default()
                })),
                token: 0,
            };
            unsafe {
                PostMessageW(hwnd, FOCUS, 0, 0);
            }
            Session {
                root: Root(node.clone()).into(),
                node,
            }
        })
        .root
        .clone()
    });
    unsafe { UiaReturnRawElementProvider(HWND(hwnd), WPARAM(w), LPARAM(l), &root).0 }
}
pub(crate) fn detach() {
    if let Some(s) = SESSION.take() {
        *s.node.tree.lock().unwrap_or_else(|e| e.into_inner()) = State::default();
        unsafe {
            let _ = UiaDisconnectProvider(&s.root);
        }
    }
}
pub(super) fn publish(ui: &Ui) {
    if !listening() {
        return;
    }
    let has_focus = unsafe { GetFocus() } == ui.hwnd();
    let menu;
    let selected = if !has_focus {
        ""
    } else if !ui.pop.menu.is_empty() {
        menu = format!("menu:{}", ui.pop.selected);
        &menu
    } else {
        &ui.pt.focus
    };
    let Some((changed, focused, live)) = SESSION.with_borrow(|session| {
        let s = session.as_ref()?;
        let mut t = s.node.tree.lock().ok()?;
        let previous = (t.last, t.items.len(), t.focus);
        let reordered = t.update(&ui.hits, ui.dpi, Scope::current(ui), selected);
        let changed = (reordered || t.last != previous.0 || t.items.len() != previous.1).then(|| s.root.clone());
        let focused = (t.focus != 0 && t.focus != previous.2).then(|| Node {
            token: t.focus,
            tree: s.node.tree.clone(),
        });
        let live=t.items.iter().find(|i|i.token>previous.0&&i.label.kind==Kind::Status)
            .map(|i|Node{token:i.token,tree:s.node.tree.clone()});
        Some((changed, focused, live))
    }) else {
        return;
    };
    unsafe {
        if let Some(root) = changed {
            let _ =
                UiaRaiseStructureChangedEvent(&root, StructureChangeType_ChildrenInvalidated, null_mut(), 0);
        }
        if let Some(node)=live{
            let child:IRawElementProviderSimple=Leaf(node).into();
            let _=UiaRaiseAutomationEvent(&child,UIA_LiveRegionChangedEventId);
        }
        if let Some(node) = focused {
            let child: IRawElementProviderSimple = Leaf(node).into();
            let _ = UiaRaiseAutomationEvent(&child, UIA_AutomationFocusChangedEventId);
        }
    }
}
pub(crate) fn focus(ui:&mut Ui,token:usize,active:bool,op:isize){
    dispatch(ui,token,active,op,None)
}
pub(crate) fn set_range(ui:&mut Ui,token:usize,active:bool,payload:isize){
    dispatch(ui,token,active,patterns::ADJUST,Some(f64::from_bits(payload as u64)))
}
fn dispatch(ui: &mut Ui, token: usize, active: bool, op:isize, adjustment:Option<f64>) {
    if !listening() {
        return;
    }
    if token == 0 {
        ui.dirty = true;
        return;
    }
    if !active || !ui.drag().is_empty() {
        return;
    }
    let current=Scope::current(ui);
    let item = SESSION.with_borrow(|s| {
        let tree=s.as_ref()?.node.tree.lock().ok()?;
        if tree.scope!=current{return None}
        tree.items.iter().find(|i|i.token as usize==token).cloned()
    });
    if let Some(i) = item
        && current.enabled(Some(&i))
        && let Some(h) = ui
            .hits
            .iter()
            .find(|h| h.id == i.id && h.label.as_deref() == Some(&i.label))
        && i.project.as_deref() == project_path(&ui.hits,h)
        && ui.current_library_hit(h)
    {
        if op!=0{
            if i.label.kind.action()!=Some(op)||ui.dirty||ui.listening_for_shortcut(){return}
            if (i.label.kind==Kind::MenuItem)!=(!ui.pop.menu.is_empty()){return}
            if op==patterns::ADJUST{
                let Some([lo,hi,step,_])=i.range else{return};
                let Some(v)=adjustment.filter(|v|*v>=lo&&*v<=hi)
                    .and_then(|v|super::kit::range::snap(v,lo,hi,step))else{return};
                ui.pt.focus=i.id.clone();
                if i.id=="scrub"{ui.pause();ui.seek(v,false);ui.follow_clock()}
                else if let Some(name)=i.id.strip_prefix("slide:"){ui.set_slider(name,v)}
                else if let Some(name)=i.id.strip_prefix("dial:"){ui.numeric(name,v.rem_euclid(360.))}
                ui.dirty=true;
                return
            }
            if op==patterns::SELECT && h.checked{return}
            let hit=h.clone();
            let more=i.id.starts_with("more:");
            if more{ui.pt.x=hit.r.x();ui.pt.y=hit.r.y();}
            ui.pt.focus=i.id;
            ui.click(hit);
            if more&&!ui.pop.menu.is_empty(){ui.pop.locked=true;}
            ui.dirty=true;
            return
        }
        if i.label.kind == Kind::MenuItem {
            if let Some(k) = h
                .meta
                .as_u64()
                .map(|k| k as usize)
                .filter(|&k| k < ui.pop.menu.len())
            {
                ui.pop.selected = k;
                ui.focus_option();
            }
        } else if ui.pop.menu.is_empty() {
            if ui.focus_library_item(&i.id){return}
            ui.pt.focus = i.id;
            ui.pt.focus_visible = true;
        }
        ui.dirty = true;
    }
}

fn missing() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}
impl Node {
    fn read<T>(&self, f: impl FnOnce(&State, Option<usize>) -> T) -> Result<T> {
        let s = self.tree.lock().map_err(|_| missing())?;
        if s.hwnd == 0 {
            return Err(missing());
        }
        let k = if self.token == 0 {
            None
        } else {
            Some(
                s.items
                    .iter()
                    .position(|i| i.token == self.token)
                    .ok_or_else(missing)?,
            )
        };
        Ok(f(&s, k))
    }
    fn fragment(&self, token: Option<i32>) -> Result<IRawElementProviderFragment> {
        let node = Node {
            tree: self.tree.clone(),
            token: token.ok_or_else(Error::empty)?,
        };
        Ok(if node.token == 0 {
            Root(node).into()
        } else {
            Leaf(node).into()
        })
    }
    fn property(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        self.read(|s, k| {
            let item = k.map(|k| &s.items[k]);
            match id {
                UIA_NamePropertyId => VARIANT::from(item.map_or("Recorduo", |i| i.label.name.as_str())),
                UIA_ControlTypePropertyId => VARIANT::from(
                    match item.map(|i| i.label.kind) {
                        None => UIA_WindowControlTypeId,
                        Some(Kind::Choice) => UIA_RadioButtonControlTypeId,
                        Some(Kind::Switch) => UIA_CheckBoxControlTypeId,
                        Some(Kind::Slider) => UIA_SliderControlTypeId,
                        Some(Kind::MenuItem) => UIA_MenuItemControlTypeId,
                        Some(Kind::Status|Kind::Text) => UIA_TextControlTypeId,
                        Some(Kind::Surface)=>UIA_PaneControlTypeId,
                        _ => UIA_ButtonControlTypeId,
                    }
                    .0,
                ),
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(s.scope.enabled(item)&&!item.is_some_and(|i|matches!(i.label.kind,Kind::Status|Kind::Text))),
                UIA_IsEnabledPropertyId => VARIANT::from(s.scope.enabled(item)),
                // UI Automation LiveSetting.Polite
                UIA_LiveSettingPropertyId if item.is_some_and(|i|i.label.kind==Kind::Status)=>VARIANT::from(1i32),
                UIA_IsRangeValuePatternAvailablePropertyId=>VARIANT::from(item.is_some_and(|i|i.range.is_some())),
                UIA_RangeValueValuePropertyId=>item.and_then(|i|i.range).map_or_else(VARIANT::default,|r|VARIANT::from(r[3])),
                UIA_RangeValueMinimumPropertyId=>item.and_then(|i|i.range).map_or_else(VARIANT::default,|r|VARIANT::from(r[0])),
                UIA_RangeValueMaximumPropertyId=>item.and_then(|i|i.range).map_or_else(VARIANT::default,|r|VARIANT::from(r[1])),
                UIA_IsTogglePatternAvailablePropertyId=>VARIANT::from(item.is_some_and(|i|i.label.kind==Kind::Switch)),
                UIA_IsSelectionItemPatternAvailablePropertyId=>VARIANT::from(item.is_some_and(|i|i.label.kind==Kind::Choice)),
                UIA_IsInvokePatternAvailablePropertyId=>VARIANT::from(item.is_some_and(|i|i.label.kind.action()==Some(patterns::INVOKE))),
                UIA_ToggleToggleStatePropertyId if item.is_some_and(|i|i.label.kind==Kind::Switch)=>VARIANT::from(i32::from(item.is_some_and(|i|i.checked))),
                UIA_SelectionItemIsSelectedPropertyId if item.is_some_and(|i|i.label.kind==Kind::Choice)=>VARIANT::from(item.is_some_and(|i|i.checked)),
                UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
                UIA_HasKeyboardFocusPropertyId if item.is_some() => VARIANT::from(s.focus == self.token),
                _ => VARIANT::default(),
            }
        })
    }
    fn bounds(&self) -> Result<UiaRect> {
        let (hwnd, r, dpi) = self.read(|s, k| (s.hwnd as super::HWND, k.map(|i| s.items[i].r), s.dpi))?;
        let mut origin = POINT::default();
        let mut rc = RECT::default();
        unsafe {
            if IsIconic(hwnd) != 0 {
                return Ok(UiaRect::default());
            }
            if ClientToScreen(hwnd, &mut origin) == 0 || GetClientRect(hwnd, &mut rc) == 0 {
                return Err(missing());
            }
        }
        let client = R(0., 0., rc.right as f32, rc.bottom as f32);
        let rect = r.map_or(client, |R(x, y, w, h)| {
            R(x * dpi, y * dpi, w * dpi, h * dpi).intersect(client)
        });
        Ok(UiaRect {
            left: origin.x as f64 + rect.0 as f64,
            top: origin.y as f64 + rect.1 as f64,
            width: rect.2.max(0.) as f64,
            height: rect.3.max(0.) as f64,
        })
    }
    fn navigate(&self, dir: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let token = self.read(|s, k| {
            let target = match (dir, k) {
                (NavigateDirection_Parent, Some(_)) => return Some(0),
                (NavigateDirection_FirstChild, None) => s.items.first(),
                (NavigateDirection_LastChild, None) => s.items.last(),
                (NavigateDirection_NextSibling, Some(i)) => s.items.get(i + 1),
                (NavigateDirection_PreviousSibling, Some(i)) => i.checked_sub(1).and_then(|i| s.items.get(i)),
                _ => None,
            };
            target.map(|i| i.token)
        })?;
        self.fragment(token)
    }
    fn runtime_id(&self) -> Result<*mut SAFEARRAY> {
        if self.token == 0 {
            return Ok(null_mut());
        }
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(Error::from_hresult(E_OUTOFMEMORY));
            }
            for (k, value) in [UiaAppendRuntimeId as i32, self.token].iter().enumerate() {
                if let Err(e) = SafeArrayPutElement(array, &(k as i32), std::ptr::from_ref(value).cast()) {
                    let _ = SafeArrayDestroy(array);
                    return Err(e);
                }
            }
            Ok(array)
        }
    }
}
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root(Node);
#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
struct Leaf(Node);
macro_rules! element {
    ($ty:ty) => {
        impl IRawElementProviderSimple_Impl for $ty {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider)
            }
            fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
                self.0.pattern(pattern)
            }
            fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
                self.0.property(id)
            }
            fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
                if self.0.token != 0 {
                    return Err(Error::empty());
                }
                let hwnd = self.0.read(|s, _| s.hwnd)?;
                unsafe { UiaHostProviderFromHwnd(HWND(hwnd as _)) }
            }
        }
        impl IRawElementProviderFragment_Impl for $ty {
            fn Navigate(&self, dir: NavigateDirection) -> Result<IRawElementProviderFragment> {
                self.0.navigate(dir)
            }
            fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
                self.0.runtime_id()
            }
            fn BoundingRectangle(&self) -> Result<UiaRect> {
                self.0.bounds()
            }
            fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
                Ok(null_mut())
            }
            fn SetFocus(&self) -> Result<()> {
                self.0.post(0)
            }
            fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
                Ok(Root(Node {
                    token: 0,
                    tree: self.0.tree.clone(),
                })
                .into())
            }
        }
    };
}
element!(Root_Impl);
element!(Leaf_Impl);
impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let r = self.0.bounds()?;
        let (x, y) = (x - r.left, y - r.top);
        if x < 0. || y < 0. || x >= r.width || y >= r.height {
            return Err(Error::empty());
        }
        let token = self.0.read(|s, _| {
            s.items
                .iter()
                .rev()
                .find(|i| i.r.contains(x as f32 / s.dpi, y as f32 / s.dpi))
                .map_or(0, |i| i.token)
        })?;
        self.0.fragment(Some(token))
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        self.0
            .fragment(self.0.read(|s, _| (s.focus != 0).then_some(s.focus))?)
    }
}
