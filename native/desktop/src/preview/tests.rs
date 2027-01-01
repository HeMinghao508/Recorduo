use super::*;
#[test]
fn failed_device_only_retires_its_own_publication(){
    let mut s=StateData {
        seq:91,epoch:4,ready:true,has_frame:true,peak:0.7,
        stop:Some(Stop::default()),..Default::default()
    };
    assert!(!s.lose_frame(90,4));
    assert!(!s.lose_frame(91,3));
    assert!(s.ready&&s.has_frame&&s.stop.is_some());
    assert!(s.lose_frame(91,4));
    assert!(!s.ready&&!s.has_frame&&s.stop.is_none());
    assert_eq!(s.peak,0.);
    s.retiring=true;
    assert!(!s.lose_frame(91,4));
}
fn fixture()->Request{
    let file=std::path::PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.recorduo");
    let model=Arc::new(Model::decode(&std::fs::read(file).unwrap()).unwrap());
    Request{revision:5,model,pointer:Arc::new(PointerTrack::default()),guides:None,audition:None,long:1280,fps:60,gain:1.,time:1.0,blur:true,play:false,epoch:0}
}
fn snapshot(p:&Preview)->(Request,u64){
    let s=p.data.lock().unwrap();(s.request.as_ref().unwrap().clone(),s.seq)
}
#[test]fn newest_sequence_owns_scrub_release(){
    let p=Preview::default();
    let mut request=fixture();
    p.submit(request.clone(),"scrub").unwrap();
    let (old,seq)=snapshot(&p);
    for i in 1..=300{
        request.time=i as f64/60.;
        p.submit(request.clone(),"scrub").unwrap();
        let s=p.data.lock().unwrap();
        assert!(s.preparing(&old,seq));assert!(!s.accepts(&old,seq));
        assert_eq!(s.request.as_ref().unwrap().time,request.time);
    }
    p.submit(request.clone(),"seek").unwrap();
    let (last,id)=snapshot(&p);
    let s=p.data.lock().unwrap();
    assert!(s.settling&&!s.scrubbing);assert!(s.accepts(&last,id));
    assert!(!s.preparing(&old,seq));assert_eq!(s.time,5.);assert_ne!(old.epoch,last.epoch)
}
#[test]
fn same_frame_scrub_keeps_in_flight_decode_until_release_or_change() {
    let p = Preview::default();
    let mut next = fixture();
    p.submit(next.clone(), "scrub").unwrap();
    let (first, seq) = snapshot(&p);
    for _ in 0..36 {
        p.submit(next.clone(), "scrub").unwrap();
    }
    assert_eq!(snapshot(&p).1, seq);
    assert!(p.data.lock().unwrap().accepts(&first, seq));
    p.data.lock().unwrap().ready = true;
    p.submit(next.clone(), "scrub").unwrap();
    assert!(p.data.lock().unwrap().ready);
    for step in 1..=6 {
        match step {
            1 => next.time += 1. / 60.,
            2 => next.fps = 30,
            3 => next.gain = 0.7,
            4 => next.pointer = Arc::new(PointerTrack::default()),
            5 => p.data.lock().unwrap().error = Some("GPU".into()),
            _ => next.blur = false,
        }
        p.submit(next.clone(), "scrub").unwrap();
        assert_eq!(snapshot(&p).1, seq + step);
    }
    let (last, last_seq) = snapshot(&p);
    p.submit(next, "seek").unwrap();
    let state = p.data.lock().unwrap();
    assert_eq!(state.seq, last_seq + 1);
    assert!(state.settling && !state.preparing(&last, last_seq));
}
#[test]fn resize_project_and_retry_break_scrub(){
    for op in ["resize","project","retry","play"]{
        let p=Preview::default();
        let mut next=fixture();
        p.submit(next.clone(),"scrub").unwrap();let (old,seq)=snapshot(&p);
        let mut command="scrub";
        match op{
            "resize"=>next.long=720,
            "project"=>{next.revision+=1;next.model=Arc::new(next.model.as_ref().clone())}
            "play"=>{command=op;next.play=true}
            _=>command=op,
        }
        p.submit(next,command).unwrap();
        assert!(!p.data.lock().unwrap().preparing(&old,seq));
        p.end_session();let s=p.data.lock().unwrap();assert!(s.request.is_none()&&!s.ready&&!s.playing&&!s.drafting&&!s.scrubbing);
    }
}
#[test]fn drag_can_publish_in_flight_frames_only_until_commit_or_escape(){
    for cancel in [false,true]{
        let p=Preview::default();let current=fixture();
        p.submit(current.clone(),"seek").unwrap();
        let mut d=current.model.as_ref().clone();
        Arc::make_mut(&mut d.metadata)["Scene"]["Shadow"]=json!(0.3);
        p.draft(5,Arc::new(d.clone())).unwrap();
        let(first,seq)=snapshot(&p);
        for value in [0.5,0.6,0.82]{
            Arc::make_mut(&mut d.metadata)["Scene"]["Shadow"]=json!(value);
            p.draft(5,Arc::new(d.clone())).unwrap();
            let s=p.data.lock().unwrap();
            assert!(s.preparing(&first,seq));assert!(!s.accepts(&first,seq))
        }
        if cancel{p.submit(current.clone(),"seek").unwrap()}else{
            p.submit(Request{model:Arc::new(d),revision:6,..current.clone()},"seek").unwrap();
        }
        let s=p.data.lock().unwrap();assert!(!s.preparing(&first,seq));
        assert_eq!(Arc::ptr_eq(&s.request.as_ref().unwrap().model,&current.model),cancel);
        assert_eq!(first.model.metadata["Scene"]["Shadow"],json!(0.3));
    }
}
#[test]fn stale_revision_cannot_change_playback_after_edit(){
    let p=Preview::default();let old=fixture();let mut current=old.clone();
    current.revision+=1;current.play=true;
    p.submit(current,"play").unwrap();
    assert!(p.draft(5,old.model.clone()).is_err());
    assert!(p.submit(old,"seek").is_err());assert!(p.data.lock().unwrap().playing)
}

impl Preview {
    // Read the rendering request, never the editor's mutable interaction state.
    pub(crate) fn inspector_driver(host: crate::Shared) -> impl FnMut() -> (u32,u32,bool,bool) {
        assert!(host.smoke);
        let mut worker=Run::default();
        move || {
            let (r,seq)=snapshot(&host.preview);
            worker.tick(&host,&r,seq).unwrap();
            (r.long,r.fps,r.play,r.blur)
        }
    }
    pub(crate) fn generated_peak(&self,value:f32) {
        let mut data=self.data.lock().unwrap();
        assert!(data.playing);
        data.peak=value;
        data.ready=true;
    }
    pub(crate) fn inspector_snapshot(&self) -> (Arc<Model>, bool, bool) {
        let (r, _) = snapshot(self);
        (r.model, r.guides.is_some(), r.play)
    }
    pub(crate) fn generated_audition_clock(&self, time: f64) {
        let mut s = self.data.lock().unwrap();
        let request = s.request.as_ref().expect("missing preview request");
        let listen = request.audition.as_ref().expect("no active audition");
        assert!(request.play && time >= listen.start && time <= listen.end);
        s.time = time;
        s.ready = true;
        s.playing = true;
    }
    // Supply only the backend's end signal. UI tick still uses real status,
    // original-time mapping, transport and the rebinding request.
    pub(crate) fn finish_generated_audition(&self){
        let mut s=self.data.lock().unwrap();
        let req=s.request.as_ref().expect("missing preview request");
        let listen=req.audition.as_ref().expect("no active audition");
        assert!(req.play);
        assert_eq!(req.model.timeline.duration(),listen.model.timeline.duration());
        s.time=listen.end;
        s.ready=true;
        s.playing=false;
    }
}

#[test]
fn unchanged_stage_release_retires_the_gesture_without_touching_history() {
    let p = Preview::default();
    let r = fixture();
    p.submit(r.clone(), "seek").unwrap();
    let stage = |draft| p.stage(r.revision, r.model.clone(), None, None, draft).unwrap();
    stage(true);
    let (gesture, seq) = snapshot(&p);
    assert!(p.data.lock().unwrap().drafting);
    stage(true);
    assert_eq!(snapshot(&p).1, seq);
    stage(false);
    let state = p.data.lock().unwrap();
    assert!(!state.drafting);
    assert_ne!(state.epoch, gesture.epoch);
    assert!(!state.preparing(&gesture, seq));
    assert!(Arc::ptr_eq(&state.request.as_ref().unwrap().model, &r.model));
}

#[test]
fn newer_scrub_skips_only_recent_intermediate_images_and_never_crosses_release() {
    let preview = Preview::default();
    let mut next = fixture();
    preview.submit(next.clone(), "scrub").unwrap();
    let (old, seq) = snapshot(&preview);
    next.time = 1.5;
    preview.submit(next.clone(), "scrub").unwrap();
    {
        let mut s = preview.data.lock().unwrap();
        let age = |n| Some(Duration::from_micros(n));
        assert!(s.compose(&old, seq, age(0)), "first image must be shown");
        s.has_frame = true;
        assert!(s.preparing(&old, seq));
        assert!(!s.compose(&old, seq, age(16_665)));
        assert!(s.compose(&old, seq, age(16_666)));
        assert_eq!(s.latest_scrub_time(&old, seq), Some(1.5));
        assert!(!s.accepts(&old, seq), "the newer clock always wins");
        assert!(s.compose(s.request.as_ref().unwrap(), s.seq, age(0)));
    }
    preview.submit(next, "seek").unwrap();
    let s = preview.data.lock().unwrap();
    assert!(!s.compose(&old, seq, Some(Duration::from_secs(1))));
    assert_eq!(s.latest_scrub_time(&old, seq), None);
    assert!(s.compose(s.request.as_ref().unwrap(), s.seq, Some(Duration::ZERO)));
}

#[test]
fn release_keeps_only_its_own_pending_scrub_read_and_never_its_publication() {
    for mode in ["same", "older", "adopted", "new-point", "quality", "pointer", "retry"] {
        let p = Preview::default();
        let mut r = fixture();
        p.submit(r.clone(), "scrub").unwrap();
        let (old, seq) = snapshot(&p);
        let token = Stop::default();
        p.data.lock().unwrap().frame_stop = Some((seq, token.clone()));
        match mode {
            "older" | "adopted" => {
                r.time -= 0.5;
                p.submit(r.clone(), "scrub").unwrap();
                let mut s = p.data.lock().unwrap();
                assert_eq!(s.track_scrub(&old, seq, old.time), Some(r.time));
                if mode == "adopted" {
                    s.track_scrub(&old, seq, r.time);
                }
                assert!(!token.cancelled());
            }
            "new-point" => r.time += 1. / 60.,
            "quality" => r.blur = !r.blur,
            "pointer" => r.pointer = Arc::new(PointerTrack::default()),
            _ => (),
        }
        p.submit(r, if mode == "retry" { "retry" } else { "seek" }).unwrap();
        assert_eq!(token.cancelled(), !matches!(mode, "same" | "adopted"), "{mode}");
        let s = p.data.lock().unwrap();
        assert!(!s.ready && !s.accepts(&old, seq));
        assert!(!s.compose(&old, seq, None));
        assert!(s.accepts(s.request.as_ref().unwrap(), s.seq));
        drop(s);
        p.end_session();
        assert!(token.cancelled());
    }
}

#[test]
#[ignore = "Private desktop and bundled High 4:4:4 Predictive recording. Silent."]
fn private_mouse_up_during_tour_read_reuses_the_seek_and_publishes_only_release() {
    use crate::shell::native_tests::{isolated_window, private_desktop};
    private_desktop(|| isolated_window(|hwnd, ui| {
        let h = &ui.host;
        let session = crate::open_demo(h).unwrap();
        let revision = session["revision"].as_u64().unwrap();
        let p = &h.preview;
        p.child.store(hwnd as isize, Ordering::Release);
        let seek = |drag| preview_control(h, revision, "seek".into(), 5.25, 640, 60,
            0., true, None, None, Some(drag)).unwrap();
        seek(true);
        let (drag, seq) = snapshot(p);
        let mut run = Run::default();
        thread::scope(|scope| {
            let release = scope.spawn(|| {
                let until = Instant::now() + Duration::from_secs(12);
                let token = loop {
                    if let Some((id, stop)) = p.data.lock().unwrap().frame_stop.clone() {
                        assert_eq!(id, seq);
                        break stop;
                    }
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(1));
                };
                seek(false);
                assert!(!token.cancelled(), "the same sample is still useful");
            });
            run.tick(h, &drag, seq).unwrap();
            release.join().unwrap();
        });
        assert!(!p.snapshot(revision).unwrap().ready && p.layer.lock().unwrap().is_none());
        assert_eq!(run.engine.as_ref().unwrap().seeks(), Some(1));
        let (end, fresh) = snapshot(p);
        assert_ne!(drag.epoch, end.epoch);
        run.tick(h, &end, fresh).unwrap();
        let status = p.snapshot(revision).unwrap();
        assert!(status.ready && !status.playing && status.time == 5.25);
        assert_eq!(run.engine.as_ref().unwrap().seeks(), Some(1));
        assert!(p.layer.lock().unwrap().is_some());
        assert_eq!(p.metrics()["frames"], 1);
        p.invalidate(true);
    }));
}
