//! COM action objects hold a stable node token, never a pointer into Ui.
//! The GUI thread validates the current modal scope again on receipt.
use super::*;
use windows::core::{BOOL,Interface};

pub(super) const INVOKE:isize=1;
pub(super) const TOGGLE:isize=2;
pub(super) const SELECT:isize=3;
pub(super) const ADJUST:isize=4;

pub(super) trait Action { fn action(self)->Option<isize>; }
impl Action for Kind {
    fn action(self)->Option<isize>{
        match self{
            Kind::Button|Kind::MenuItem=>Some(INVOKE),
            Kind::Switch=>Some(TOGGLE),
            Kind::Choice=>Some(SELECT),
            Kind::Slider=>Some(ADJUST),
            Kind::Status|Kind::Text|Kind::Surface=>None
        }
    }
}
impl Node{
    pub(super) fn pattern(&self,pattern:UIA_PATTERN_ID)->Result<IUnknown>{
        let action=self.read(|s,k|k.and_then(|k|s.items[k].label.kind.action()))?;
        match (action,pattern) {
            (Some(INVOKE),UIA_InvokePatternId)=>{
                let v:IInvokeProvider=Invoke(self.clone()).into();
                v.cast()
            }
            (Some(TOGGLE),UIA_TogglePatternId)=>{
                let v:IToggleProvider=Toggle(self.clone()).into();
                v.cast()
            }
            (Some(ADJUST),UIA_RangeValuePatternId)=>{
                self.range()?;
                let v:IRangeValueProvider=Adjust(self.clone()).into();
                v.cast()
            }
            (Some(SELECT),UIA_SelectionItemPatternId)=>{
                let v:ISelectionItemProvider=Select(self.clone()).into();
                v.cast()
            }
            _=>Err(Error::empty())
        }
    }
    fn range(&self)->Result<[f64;4]>{
        self.read(|s,k|k.and_then(|k|s.items[k].range))?.ok_or_else(missing)
    }
    fn checked(&self)->Result<bool>{
        self.read(|s,k|k.is_some_and(|k|s.items[k].checked))
    }
    pub(super) fn post(&self,op:isize)->Result<()>{
        let hwnd=self.read(|s,k|{
            if !s.scope.enabled(k.map(|i|&s.items[i])){return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)))}
            if k.is_some_and(|k|matches!(s.items[k].label.kind,Kind::Status|Kind::Text)){return Err(missing())}
            if op!=0&&k.and_then(|k|s.items[k].label.kind.action())!=Some(op){
                return Err(missing())
            }
            Ok(s.hwnd)
        })??;
        if unsafe{PostMessageW(hwnd as _,FOCUS,self.token as usize,op)}==0{return Err(missing())}
        Ok(())
    }
}

#[implement(IInvokeProvider)]
struct Invoke(Node);
impl IInvokeProvider_Impl for Invoke_Impl {
    fn Invoke(&self)->Result<()>{self.0.post(INVOKE)}
}
#[implement(IToggleProvider)]
struct Toggle(Node);
impl IToggleProvider_Impl for Toggle_Impl {
    fn Toggle(&self)->Result<()>{self.0.post(TOGGLE)}
    fn ToggleState(&self)->Result<ToggleState>{
        Ok(if self.0.checked()?{ToggleState_On}else{ToggleState_Off})
    }
}
#[implement(ISelectionItemProvider)]
struct Select(Node);
impl ISelectionItemProvider_Impl for Select_Impl{
    fn Select(&self)->Result<()>{self.0.post(SELECT)}
    fn AddToSelection(&self)->Result<()>{
        if self.0.checked()?{Ok(())}else{Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))}
    }
    fn RemoveFromSelection(&self)->Result<()>{
        if self.0.checked()?{Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))}else{Ok(())}
    }
    fn IsSelected(&self)->Result<BOOL>{Ok(self.0.checked()?.into())}
    fn SelectionContainer(&self)->Result<IRawElementProviderSimple>{Err(Error::empty())}
}

#[implement(IRangeValueProvider)]
struct Adjust(Node);
impl IRangeValueProvider_Impl for Adjust_Impl{
    fn Value(&self)->Result<f64>{Ok(self.0.range()?[3])}
    fn IsReadOnly(&self)->Result<BOOL>{self.0.read(|s,k|(!s.scope.enabled(k.map(|i|&s.items[i]))).into())}
    fn Minimum(&self)->Result<f64>{Ok(self.0.range()?[0])}
    fn Maximum(&self)->Result<f64>{Ok(self.0.range()?[1])}
    fn SmallChange(&self)->Result<f64>{
        let [lo,hi,step,_]=self.0.range()?;
        Ok(if step>0.{step}else{(hi-lo)/100.})
    }
    fn LargeChange(&self)->Result<f64>{Ok(10.*self.SmallChange()?)}
    fn SetValue(&self,v:f64)->Result<()>{
        let [lo,hi,_,_]=self.0.range()?;
        if !(lo..=hi).contains(&v){return Err(Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG))}
        let (hwnd,enabled)=self.0.read(|s,k|(s.hwnd,s.scope.enabled(k.map(|i|&s.items[i]))))?;
        if !enabled{return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)))}
        if unsafe{PostMessageW(hwnd as _,SET_RANGE,self.0.token as usize,v.to_bits()as isize)}==0{return Err(missing())}
        Ok(())
    }
}
