fn main(){
    let home=std::env::current_exe().expect("Path").parent().unwrap().to_owned();
    if let Some(exit)=recording::worker_mode(&home){std::process::exit(exit)}
    let args=std::env::args_os().skip(1).collect::<Vec<_>>();
    let launch=match launch::Launch::resolve(&home,&args,std::env::var_os("APPDATA")){Ok(l)=>l, Err(e)=>{launch::message(&e.to_string());return}};
    let (slot,_lease)=match launch::Session::window(&launch.id,launch.smoke){
        Ok(Some(window))=>window, Ok(None)=>return,Err(e)=>{launch::message(&e.to_string());return}
    };
    if let Err(e)=launch.prepare(){launch::message(&e.to_string());return}
    launch.identify();
    let folder=launch.profile.clone();
    std::panic::set_hook(Box::new(move|e|launch::log(&folder,&e.to_string())));
    let runtime = match setup::prepare(&home, launch.smoke) {
        Ok(Some(runtime)) => runtime,
        Ok(None) => return,
        Err(e) => {
            launch::log(&launch.profile, &e);
            if !launch.smoke { launch::message(&e); }
            std::process::exit(1);
        }
    };
    // Keep the verified runtime lease in scope until all jobs have stopped.
    let host=Arc::new(Host{data:Some(launch.profile.clone()),videos:launch.videos,incoming:Mutex::new(launch.incoming),
        runtime_dir:Some(runtime.directory), codecs:OnceLock::from(Ok(runtime.codecs)),
        home,slot,smoke:launch.smoke,..Host::default()});
    let outcome=launch::guard(|| {
        mio_skia::set_home(host.codecs()?.component_root())?;
        shell::run(host.clone())
    });
    host.speech.cancel(None);
    host.movie.cancel(true);
    host.shelf.stop();
    host.recorder.shutdown();
    host.preview.invalidate(true);
    host.preview.join();
    host.movie.join();
    host.speech.join();
    sr::shutdown();
    let _=host.flush_tools();
    if let Err(e)=outcome{
        launch::log(&launch.profile,&e);
        if !host.smoke{launch::message(&e)}
        std::process::exit(1);
    }
}
