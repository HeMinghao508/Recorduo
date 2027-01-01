//! One modal owner for native project, subtitle and render dialogs. No locks
//! on the active editor cross Show. The caller revalidates its snapshot.
use std::{path::{Path,PathBuf},sync::atomic::Ordering};
use windows::{
    Win32::{Foundation::{ERROR_CANCELLED,HWND},System::Com::*,UI::Shell::{Common::COMDLG_FILTERSPEC,*}},
    core::{HSTRING,PCWSTR,PWSTR,Result},
};

pub(crate) struct Apartment;
impl Apartment{
    pub(crate) fn enter()->Result<Self>{
        unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED|COINIT_DISABLE_OLE1DDE).ok()?}
        Ok(Self)
    }
}
impl Drop for Apartment{
    fn drop(&mut self){unsafe{CoUninitialize()}}
}

pub(crate) fn path_from_shell(s:PWSTR)->PathBuf{
    unsafe{
        use std::os::windows::ffi::OsStringExt;
        let path=PathBuf::from(std::ffi::OsString::from_wide(s.as_wide()));
        CoTaskMemFree(Some(s.0.cast()));
        path
    }
}

pub(crate) fn documents()->Option<PathBuf>{
    #[cfg(test)]
    if crate::shell::native_tests::picker_armed(){return std::env::var_os("MIO_ORACLE_DIR").map(PathBuf::from)}
    let _sta=Apartment::enter().ok()?;
    unsafe{SHGetKnownFolderPath(&FOLDERID_Documents,KF_FLAG_DONT_VERIFY,None).ok().map(path_from_shell)}
}

pub(crate) const IMAGES:&[&str]=&["png","jpg","jpeg","webp","bmp"];
pub(crate) type Filters<'a>=&'a [(&'a str,&'a [&'a str])];
impl crate::Host{
    pub(crate) fn pick_asset(&self,title:&str,filters:Filters)->std::result::Result<Option<PathBuf>,String>{
        #[cfg(test)]
        if !crate::shell::native_tests::picker_armed(){
            return Ok(crate::inspector::picker::take(&self.profile(),&self.home));
        }
        self.choose(title,filters,None,None)
    }
    pub(crate) fn choose(&self,title:&str,filters:Filters,name:Option<&str>,folder:Option<&Path>)
        ->std::result::Result<Option<PathBuf>,String>{
        #[cfg(test)]
        assert!(crate::shell::native_tests::picker_armed(),"unplanned system dialog");
        let owner=HWND(self.window.load(Ordering::Acquire)as _);
        let selected=show(owner,title,filters,name,folder).map_err(|e|format!("文件选择失败 · File dialog failed ({e})"))?;
        if let Some(path)=&selected{
            crate::store::local(path)?;
            if !path.extension().is_some_and(|ext|filters.iter().any(|(_,all)|all.iter().any(|s|ext.eq_ignore_ascii_case(s)))){
                return Err("文件扩展名不受支持 · Unsupported extension".into())
            }
        }
        Ok(selected)
    }
}

fn show(owner:HWND,title:&str,filters:Filters,name:Option<&str>,folder:Option<&Path>)->Result<Option<PathBuf>>{
    let _sta=Apartment::enter()?;
    let strings=filters.iter().map(|(label,ext)|{
        let spec=ext.iter().map(|x|format!("*.{x}")).collect::<Vec<_>>().join(";");
        (HSTRING::from(*label),HSTRING::from(spec))
    }).collect::<Vec<_>>();
    let specs=strings.iter().map(|(name,ext)|COMDLG_FILTERSPEC{
        pszName:PCWSTR(name.as_ptr()),pszSpec:PCWSTR(ext.as_ptr())
    }).collect::<Vec<_>>();
    unsafe{
        let class=if name.is_some(){FileSaveDialog}else{FileOpenDialog};
        let dialog:IFileDialog=CoCreateInstance(&class,None,CLSCTX_INPROC_SERVER)?;
        let flags=if name.is_some(){FOS_OVERWRITEPROMPT|FOS_STRICTFILETYPES}else{FOS_FILEMUSTEXIST};
        dialog.SetOptions(dialog.GetOptions()?|FOS_NOCHANGEDIR|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_DONTADDTORECENT|flags)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.SetFileTypes(&specs)?;
        if let Some(name)=name{
            dialog.SetDefaultExtension(&HSTRING::from(filters[0].1[0]))?;
            dialog.SetFileName(&HSTRING::from(name))?;
        }
        if let Some(dir)=folder.filter(|p|p.is_dir()){
            let item:IShellItem=SHCreateItemFromParsingName(&HSTRING::from(dir.as_os_str()),None)?;
            dialog.SetFolder(&item)?;
        }
        #[cfg(test)]
        let _fixture=crate::shell::native_tests::arm_prompt(&dialog,owner,title,name,folder)?;
        match dialog.Show((!owner.is_invalid()).then_some(owner)){
            Ok(())=>Ok(Some(path_from_shell(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?))),
            Err(e) if e.code()==ERROR_CANCELLED.to_hresult()=>Ok(None),
            Err(e)=>Err(e),
        }
    }
}
