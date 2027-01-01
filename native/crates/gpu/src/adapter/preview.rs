//! Keep one empty D3D11 device on the preview thread. A renderer takes the
//! slot exclusively and returns it only after unbinding its resources. The UI
//! compositor, concurrent exports and recovery attempts never borrow it.
use super::*;
use std::cell::RefCell;

thread_local! {
    static ACTIVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static IDLE:RefCell<Option<Selected>>=const{RefCell::new(None)};
}

/// Scope to one long-lived preview worker, not to an individual project.
pub fn with_preview_device<T>(worker:impl FnOnce()->T)->T{
    if ACTIVE.replace(true){return worker()}
    struct Scope;
    impl Drop for Scope{
        fn drop(&mut self){
            ACTIVE.set(false);
            invalidate();
        }
    }
    let _scope=Scope;
    worker()
}

pub fn has_idle_preview_device()->bool{IDLE.with_borrow(Option::is_some)}

/// Called by the preview worker outside the application lock after its idle grace.
pub fn release_idle_preview_device(){invalidate()}

pub(super) fn invalidate(){
    drop(IDLE.take());
}

fn current(device:&ID3D11Device,adapter:&IDXGIAdapter3)->bool{
    unsafe{
        device.GetDeviceRemovedReason().is_ok()&&
            adapter.GetParent::<IDXGIFactory1>().is_ok_and(|f|f.IsCurrent().as_bool())
    }
}

pub(crate) fn acquire()->Result<Selected>{
    if ACTIVE.get()&&RECOVERY.get()==0
        &&let Some(slot)=IDLE.take()
        &&current(&slot.0,&slot.2){
        return Ok(slot)
    }
    preferred()
}

pub(crate) fn retire(device:&ID3D11Device,context:&ID3D11DeviceContext,adapter:&IDXGIAdapter3){
    if !ACTIVE.get()||RECOVERY.get()!=0||std::thread::panicking()||!current(device,adapter){return}
    let Ok(desc)=(unsafe{adapter.GetDesc1()})else{return};
    // A driver-side allocation must not keep the old movie or render target
    // attached to an otherwise idle immediate context.
    unsafe{
        context.ClearState();
        context.Flush();
    }
    IDLE.set(Some((device.clone(),context.clone(),adapter.clone(),desc)));
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn preview_lease_is_exclusive_thread_bound_and_cleared_on_recovery_and_exit(){
        with_preview_device(||{
            let first=acquire().unwrap();
            let other=acquire().unwrap();
            assert_ne!(first.0,other.0);
            retire(&first.0,&first.1,&first.2);
            let reuse=acquire().unwrap();
            assert_eq!(first.0,reuse.0);
            assert!(IDLE.with_borrow(Option::is_none));
            retire(&reuse.0,&reuse.1,&reuse.2);
            std::thread::spawn(||{
                assert!(!ACTIVE.get());
                assert!(IDLE.with_borrow(Option::is_none));
            }).join().unwrap();
            recover(1);
            assert!(IDLE.with_borrow(Option::is_none));
            retire(&other.0,&other.1,&other.2);
            assert!(IDLE.with_borrow(Option::is_none));
            recover(0);
            retire(&other.0,&other.1,&other.2);
            assert!(has_idle_preview_device());
            release_idle_preview_device();
            assert!(!has_idle_preview_device());
            retire(&other.0,&other.1,&other.2);
        });
        assert!(IDLE.with_borrow(Option::is_none));
        assert!(!ACTIVE.get());
    }
}
