use super::*;
pub(super) struct View{pub(super) feed:Arc<Feed>}
pub fn change(h:&Shared,camera:Option<Device>)->Result<()>{
    interactive(h)?;
    let hub=&h.recorder;
    let _switch=hub.switching.lock().unwrap();
    if hub.current().is_ok(){return Err("录制中无法切换摄像头".into())}
    let old=hub.camera.lock().unwrap().take();
    if let Some(v)=old{v.feed.close()}
    if let Some(device)=camera{
        let feed=Arc::new(Feed::open(&h.ffmpeg_dir(),device)?);
        *hub.camera.lock().unwrap()=Some(View{feed});
    }
    Ok(())
}
pub fn frame(h:&Shared,bytes:&mut [u8],version:&mut u64)->Result<bool>{
    let feed=h.recorder.camera.lock().unwrap().as_ref().map(|v|v.feed.clone());
    if let Some(f)=feed{f.copy(bytes,version)}else{Ok(false)}
}
pub(super) fn selected(_host:&Host,hub:&Hub,options:&Options,dir:&Path,_prefs:&mut Preferences)->Result<Option<Arc<Feed>>> {
    let view=hub.camera.lock().unwrap().take();
    if let Some(v)=view{
        if Some(&v.feed.device)==options.camera.as_ref(){return Ok(Some(v.feed))}
        v.feed.close()
    }
    options.camera.clone().map(|c|Feed::open(dir,c).map(Arc::new)).transpose()
}
