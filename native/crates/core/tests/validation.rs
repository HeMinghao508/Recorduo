use mio_core::model::{MAX_PROJECT, Model};
use serde_json::{Value, json};

fn basic() -> Value {
    json!({"Source":"source.mp4","Width":1920,"Height":1080,"Fps":60,"SourceDuration":4,"Clips":[{"Out":4}]})
}
fn merge(input: &Value, overrides: Value) -> Value {
    let mut doc = input.clone();
    doc.as_object_mut()
        .unwrap()
        .extend(overrides.as_object().unwrap().clone());
    doc
}

#[test]
fn original_decisions() {
    let mut cases = vec![];
    let mut test = |id: &str, input: Value, accepted: bool| {
        let result = Model::decode(&serde_json::to_vec(&input).unwrap());
        assert_eq!(result.is_ok(), accepted, "{id}: {:?}", result.err());
        cases.push(json!({"id":id,"input":input,"accepted":accepted}));
    };
    let base = basic();
    test("sparse", base.clone(), true);
    for key in [
        "Source",
        "Clips",
        "Width",
        "Height",
        "Fps",
        "SourceDuration",
    ] {
        let mut doc = base.clone();
        doc.as_object_mut().unwrap().remove(key);
        test(&format!("missing {key}"), doc, false);
    }
    for key in [
        "Scene",
        "Cursor",
        "Camera",
        "CaptionStyle",
        "Shortcuts",
        "Sounds",
        "Zooms",
        "Audio",
        "Annotations",
        "Captions",
        "Clips",
    ] {
        test(
            &format!("null {key}"),
            merge(&base, json!({key:null})),
            false,
        );
        test(
            &format!("invalid {key}"),
            merge(&base, json!({key:3})),
            false,
        );
    }
    for key in [
        "PendingWebcamStyle",
        "Microphone",
        "PointerPath",
        "Webcam",
        "Ducking",
    ] {
        test(
            &format!("optional {key}"),
            merge(&base, json!({key:null})),
            true,
        );
    }
    for (i, patch) in [
        json!({"Source":"  "}),
        json!({"Version":2}),
        json!({"Version":null}),
        json!({"Clips":[]}),
        json!({"Clips":[null]}),
        json!({"Clips":[{"Out":0}]}),
        json!({"Clips":[{"In":-1,"Out":2}]}),
        json!({"Clips":[{"Out":4.00101}]}),
        json!({"Clips":[{"Out":3,"Speed":0.24}]}),
        json!({"Clips":[{"Out":2,"Speed":20.1}]}),
        json!({"SourceDuration":604801,"Clips":[{"Out":604801}]}),
        json!({"SourceDuration":600000,"Clips":[{"Out":500000},{"Out":1e-30}]}),
        json!({"Width":16385}),
        json!({"Width":1}),
        json!({"Width":8192,"Height":8193}),
        json!({"Height":0}),
        json!({"SourceDuration":0}),
        json!({"Fps":0}),
        json!({"Scene":{"Aspect":0.0499}}),
        json!({"Scene":{"Aspect":20.1}}),
        json!({"Scene":{"CropAspect":0.01}}),
        json!({"Scene":{"CropLeft":-0.1}}),
        json!({"Scene":{"CropLeft":0.4,"CropRight":0.6}}),
        json!({"Scene":{"CropBottom":1}}),
        json!({"Scene":{"Aspect":"1.5"}}),
        json!({"CaptionStyle":{"Card":null}}),
        json!({"Cursor":{"Library":null}}),
        json!({"Camera":{"Motion":"Fast"}}),
        json!({"Shortcuts":{"Size":0.39}}),
        json!({"Shortcuts":{"Size":3.01}}),
        json!({"Shortcuts":{"Hold":0.19}}),
        json!({"Shortcuts":{"Hold":5.01}}),
        json!({"Shortcuts":{"IslandTopMargin":301}}),
        json!({"Sounds":{"MouseVolume":-1}}),
        json!({"Sounds":{"KeyboardVolume":1.1}}),
        json!({"SystemAudio":true}),
        json!({"Volume":"bad"}),
        json!({"Microphone":{"Path":" "}}),
        json!({"Microphone":{"Path":"m","Voice":null}}),
        json!({"Microphone":{"Path":"m","Volume":4.01}}),
        json!({"Microphone":{"Path":"m","Voice":{"Strength":1.1}}}),
        json!({"Ducking":{"Regions":[]}}),
        json!({"Ducking":{"Regions":[{"End":2}],"ReductionDb":0}}),
        json!({"Ducking":{"Regions":[{"End":2},{"Start":1,"End":3}]}}),
        json!({"Ducking":{"Regions":[{"End":4.002}]}}),
    ]
    .into_iter()
    .enumerate()
    {
        test(&format!("invalid metadata {i}"), merge(&base, patch), false);
    }
    for (i,patch)in [
        json!({"Version":1,"Scene":{"Aspect":0.05,"CropAspect":null}}),
        json!({"Scene":{"Aspect":20,"CropAspect":0,"BorderWidth":300}}),
        json!({"Scene":{"CropLeft":0.3,"CropRight":0.69,"CropAspect":20}}),
        json!({"Width":16384,"Height":4096}),json!({"Width":1,"Height":1}),
        json!({"SourceDuration":604800,"Clips":[{"Out":604800}]}),
        json!({"Clips":[{"Out":4.001,"Speed":20},{"Out":3,"Speed":0.25}]}),
        json!({"Camera":{"Motion":1,"Tuning":{"Spring":{"Mass":50}}}}),
        json!({"Shortcuts":{"Size":0.4,"Hold":5,"IslandTopMargin":300}}),
        json!({"Shortcuts":{"Size":3,"Hold":0.2,"IslandTopMargin":null}}),
        json!({"Sounds":{"MouseVolume":0,"KeyboardVolume":1}}),
        json!({"Ducking":{"Regions":[{"End":1},{"Start":1,"End":4.001}],"ReductionDb":30}}),
        json!({"SystemAudio":true,"HasAudio":true,"Microphone":{"Path":"m","Volume":4,"Voice":{"Strength":1}}}),
        json!({"Duration":"ignored","Aspect":"ignored","SourceGain":-100,"Unknown":{"saved":true}}),
    ].into_iter().enumerate(){test(&format!("valid metadata {i}"),merge(&base,patch),true);}
    for (key, valid) in [
        ("Zooms", json!({"End":2})),
        ("Annotations", json!({"End":1,"Kind":"arrow"})),
        ("Captions", json!({"End":1,"Text":""})),
        ("Audio", json!({"Out":1,"Path":"a.flac"})),
    ] {
        test(
            &format!("{key} sparse"),
            merge(&base, json!({key:[valid]})),
            true,
        );
        test(
            &format!("{key} null entry"),
            merge(&base, json!({key:[null]})),
            false,
        );
        test(
            &format!("{key} negative start"),
            merge(&base, json!({key:[merge(&valid,json!({"Start":-1}))]})),
            false,
        );
        if key != "Audio" {
            test(
                &format!("{key} empty span"),
                merge(&base, json!({key:[merge(&valid,json!({"Start":3}))]})),
                false,
            );
        }
    }
    for (i, x) in [
        json!({"Scale":0}),
        json!({"Scale":1e45}),
        json!({"Transition":1e45}),
        json!({"ExitTransition":0}),
        json!({"ExitTransition":-1}),
        json!({"Follow":null}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid zoom {i}"),
            merge(&base, json!({"Zooms":[merge(&x,json!({"End":2}))]})),
            false,
        );
    }
    test(
        "old zoom timing",
        merge(
            &base,
            json!({"Zooms":[{"End":2,"Transition":-1,"ExitTransition":null}]}),
        ),
        true,
    );
    for (i, x) in [
        json!({"Text":null}),
        json!({"Beats":[null]}),
        json!({"Beats":[{"Offset":1.2}]}),
        json!({}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid caption {i}"),
            merge(&base, json!({"Captions":[merge(&x,json!({"End":2}))]})),
            false,
        );
    }
    let a = json!({"Path":"a","Out":2});
    for (i, x) in [
        json!({"In":-1}),
        json!({"In":2}),
        json!({"Speed":0.24}),
        json!({"Speed":4.01}),
        json!({"Volume":null}),
        json!({"Path":" "}),
        json!({"SourceDuration":"x"}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid music {i}"),
            merge(&base, json!({"Audio":[merge(&a,x)]})),
            false,
        );
    }
    test(
        "music defaults",
        merge(
            &base,
            json!({"Audio":[{"Path":"b","Out":4,"Volume":-1,"Speed":0.25,"End":0},{"Path":"b","Out":4,"Speed":4}]}),
        ),
        true,
    );

    let mark = json!({"Kind":"rect","End":2});
    for (i, x) in [
        json!({"Kind":null}),
        json!({"Text":null}),
        json!({"X":1.1}),
        json!({"Y":-1}),
        json!({"Width":0}),
        json!({"Width":1.1}),
        json!({"Height":0}),
        json!({"Height":20.1}),
        json!({"Shadow":1.1}),
        json!({"Glow":-0.01}),
        json!({"Loupe":{"Zoom":6.1}}),
        json!({"Loupe":{"Zoom":0.9}}),
        json!({"Loupe":{"Shadow":-1}}),
        json!({"Loupe":{"Refraction":1.1}}),
        json!({"Spot":{"Shape":"square"}}),
        json!({"Spot":{"Shape":null}}),
        json!({"OriginalFrame":{"Aspect":1,"Width":1,"Height":20,"Padding":0.49}}),
        json!({"OriginalFrame":{"Aspect":0.01,"Width":1,"Height":20}}),
        json!({"OriginalFrame":{"Aspect":1,"Width":0,"Height":20}}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid annotation {i}"),
            merge(&base, json!({"Annotations":[merge(&mark,x)]})),
            false,
        );
    }
    for shape in ["circle", "ellipse", "rect"] {
        let patch = json!({"X":1,"Y":0,"Width":1,"Height":20,"Shadow":0,"Glow":1,"Spot":{"Shape":shape},
            "Loupe":{"Zoom":6,"Refraction":0,"Shadow":1},"OriginalFrame":{"Aspect":0.05,"Width":1,"Height":20,"Padding":0.48}});
        test(
            shape,
            merge(&base, json!({"Annotations":[merge(&mark,patch)]})),
            true,
        );
    }
    let placement = json!({"X":1,"Y":0,"Size":0.15});
    let key = json!({"Time":0,"Placement":placement});
    let webcam =
        json!({"Path":"webcam","Duration":4,"Keys":[key,{"Time":4,"Placement":{"Size":0.65}}]});
    for (i, x) in [
        json!({"Path":null}),
        json!({"Path":" "}),
        json!({"Duration":0}),
        json!({"Keys":[]}),
        json!({"Keys":[key,key]}),
        json!({"Keys":[{"Time":1,"Placement":placement}]}),
        json!({"Keys":[key,{"Time":5,"Placement":placement}]}),
        json!({"Keys":[{"Placement":{"Size":0.149}}]}),
        json!({"Replacement":{"Path":"img","Fps":1}}),
        json!({"Replacement":{"Path":"vid","Duration":1,"Fps":241}}),
        json!({"Replacement":{"Path":"vid","Duration":1}}),
        json!({"Replacement":{"Path":" "}}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid camera {i}"),
            merge(&base, json!({"Webcam":merge(&webcam,x)})),
            false,
        );
    }
    for (i, x) in [
        json!({"Margin":161}),
        json!({"Softness":0.09}),
        json!({"Shrink":0.81}),
        json!({"Roundness":-1}),
        json!({"Shadow":2}),
        json!({"LightAngle":361}),
        json!({"Blur":2.1}),
        json!({"Size":0.66}),
        json!({"Fixed":{"X":-1,"Size":0.2}}),
    ]
    .into_iter()
    .enumerate()
    {
        test(
            &format!("invalid style {i}"),
            merge(&base, json!({"Webcam":merge(&webcam,x.clone())})),
            false,
        );
        test(
            &format!("invalid pending style {i}"),
            merge(&base, json!({"PendingWebcamStyle":x})),
            false,
        );
    }
    test("valid webcam", merge(&base, json!({"Webcam":webcam})), true);
    for (i, media) in [
        json!({"Path":"img"}),
        json!({"Path":"video","Duration":3,"Fps":240}),
    ]
    .into_iter()
    .enumerate()
    {
        let style = json!({"Path":null,"Replacement":media,"Margin":160,"Shrink":0.8,"Softness":0.1,"Outline":null,"Fixed":placement});
        test(
            &format!("media-only {i}"),
            merge(&base, json!({"Webcam":merge(&webcam,style)})),
            true,
        );
    }
    let mut nested = json!(true);
    for i in 1..=16 {
        nested = json!({"next":nested});
        test(
            &format!("depth {}", i + 1),
            merge(&base, json!({"unknown":nested})),
            i < 16,
        );
    }
    if let Some(file) = std::env::var_os("MIO_VALIDATION_MATRIX") {
        std::fs::write(file, serde_json::to_vec(&cases).unwrap()).unwrap();
    }
    println!("{} validation cases", cases.len());
}
#[test]
fn byte_budget_bom_and_roundtrip() {
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    let input = merge(
        &basic(),
        json!({"Future":{"x":123},"Zooms":[{"End":1}],"Audio":[{"Out":1,"Path":"b"}]}),
    );
    bytes.extend(serde_json::to_vec(&input).unwrap());
    bytes.resize(MAX_PROJECT, b' ');
    let model = Model::decode(&bytes).unwrap();
    assert_eq!(model.visual[0][0].start, 0.);
    assert_eq!(model.music[0].start, 0.);
    assert_eq!(model.to_document()["Future"], input["Future"]);
    assert_eq!(model, Model::parse(model.to_document()).unwrap());
    bytes.push(b' ');
    assert!(Model::decode(&bytes).is_err());
    assert!(Model::decode(b"{").is_err());
    assert!(Model::decode(b"null").is_err());
}
#[test]
fn sparse_analysis_is_usable_by_the_mixer() {
    let model = Model::parse(merge(&basic(), json!({"Ducking":{"Regions":[{"End":1}]}}))).unwrap();
    let doc = model.to_document();
    assert_eq!(doc["Ducking"]["Regions"][0]["Start"], 0);
    assert_eq!(doc["Ducking"]["Enabled"], false);
    assert_eq!(doc["Ducking"]["Microphone"], false);
    assert_eq!(model, Model::parse(doc).unwrap());
}
