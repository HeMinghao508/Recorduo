// One uncut file per scene. The first one occupies the editor preview.
// Each cue is [seconds, English, Simplified Chinese]. Both languages share a clock.
window.recorduoScenes = [
  {
    id: "camera", file: "01", duration: 15.016667, label: "Auto zoom", corner: "bottom-right", icon: "pick",
    stream: {save:"19253bf79f", saveBytes:185570, still:"18fe204a1c", lite:"7738bf0039", hd:"249695bc54", bytes:319566},
    // Source seconds and lens magnification. The actual moves are baked into 01.mp4.
    autoZoom: [
      {start:0.62, end:4.60, scale:1.5},
      {start:4.60, end:7.20, scale:2},
      {start:9.45, end:14.17, scale:1.5}
    ],
    headline: "Recorduo zooms in as you click.",
    description: "Three shots, framed automatically.",
    cues: [
      [.62, "The project zooms to 1.5×.", "点击项目，镜头放大到 1.5 倍。"],
      [4.60, "Settings come into focus at 2×.", "切换外观时，画面放大到 2 倍。"],
      [7.20, "The whole window comes into view.", "镜头拉远，看清窗口全貌。"],
      [9.45, "The menu opens at 1.5×.", "展开菜单，镜头再次放大到 1.5 倍。"],
      [14.17, "Back to the full view.", "操作结束，镜头回到全景。"]
    ],
    alt: "The view zooms in and out as the cursor pins a project, switches themes, and changes the app language.",
    zh: {
      label: "自动运镜",
      headline: "缩放镜头会自动生成。",
      description: "这段演示里有三个镜头。",
      alt: "光标在项目库里置顶项目、切换外观和语言，镜头随操作平滑推近和拉远。"
    }
  },
  {
    id: "timeline", file: "02", revision: "fa6e0ef0", label: "Timeline editing", corner: "bottom-right", icon: "cut",
    stream: {save:"b8b2d843ed", saveBytes:274453, still:"efaaad1584", lite:"26b5f14a95", hd:"fdf749ebf6", bytes:499353},
    heading: "Make polished videos without prior editing experience.",
    summary: "Editing is as easy as drawing.\nDrag to adjust a zoom. Draw a box to highlight a detail.",
    headline: "Adjust each shot on the timeline.",
    description: "Double-click the track to add a zoom.",
    cues: [
      [3.52, "Drag either edge to change the timing.", "拖动镜头两端，调整停留时长。"],
      [8.3, "Preview the new timing.", "预览调整后的镜头。"],
      [13.52, "Draw a box around the key detail.", "给画面里的重点加上标注。"]
    ],
    alt: "A purple zoom layer is resized on the timeline. The preview shows the new timing, then a rectangle highlights a project thumbnail.",
    zh: {
      label: "时间轴剪辑",
      heading: "无需剪辑技巧，就能做出精美的视频。",
      summary: "剪辑，就像画画一样简单。\n拖动镜头两端调整时长，画个框标出重点。",
      headline: "在时间轴上调整镜头。",
      description: "双击轨道，就能添加缩放。",
      alt: "拖动紫色镜头图层，预览调整后的运镜，再为项目缩略图添加矩形标注。"
    }
  },
  {
    id: "loupe", file: "03", label: "Magnifier", corner: "bottom-right", icon: "magnify",
    stream: {save:"89c097d6e2", saveBytes:79687, still:"157cd52584", lite:"c2fd0aae69", hd:"2a23894da7", bytes:138772},
    heading: "A closer look, in context.",
    summary: "Bring one line of code into focus.\nViewers can still see where it fits.",
    headline: "Follow one line of code.",
    description: "The rest of the screen stays in place.",
    alt: "A glass lens magnifies the expression being typed while the surrounding interface stays in place.",
    zh: {
      label: "玻璃放大",
      heading: "看清细节，也看得见全局。",
      summary: "放大一行代码，周围的界面留在原位。\n观众看得清你输入的内容，也知道该在哪里操作。",
      headline: "放大正在输入的这行代码。",
      description: "周围的界面依然留在原位。",
      alt: "玻璃放大镜聚焦正在输入的表达式，周围保留原画面。"
    }
  },
  {
    id: "recording", file: "04", mount: "recording", label: "Screen recording", corner: "bottom-right", icon: "display",
    stream: {save:"d35c3463be", saveBytes:132365, still:"d349e7dc3a", lite:"92252571bb", hd:"302b94171d", bytes:243203},
    headline: "Set up your recording.",
    description: "Click a window to select it.",
    cues: [
      [3.85, "Turn on the mic for narration.", "打开麦克风，录下讲解。"],
      [5.38, "Include system audio, too.", "再打开系统声音。"],
      [7.42, "Ready to record.", "窗口和声音都准备好了。"]
    ],
    alt: "The recording toolbar selects the Recorduo project window, then enables the microphone and system audio.",
    zh: {
      label: "屏幕录制",
      headline: "录制设置，都在浮条上。",
      description: "点一下，选中要录的窗口。",
      alt: "用录制浮条选中 Recorduo 项目库窗口，随后开启麦克风和系统声音。"
    }
  },
  {
    id: "webcam", file: "05", mount: "webcam", label: "Camera layouts", corner: "top-left", icon: "cam",
    stream: {save:"93f2633180", saveBytes:82793, still:"1d5f85421b", lite:"743121940b", hd:"6236f51d36", bytes:150577},
    headline: "Layout",
    description: "Picture-in-picture",
    // Layout changes in the supplied edit. Panning or reshaping the inset
    // still counts as picture-in-picture.
    cues: [
      [.68, "Full-screen camera", "摄像头全屏"],
      [1.52, "Picture-in-picture", "画中画"],
      [4.18, "Screen only", "仅屏幕"],
      [4.8, "Picture-in-picture", "画中画"]
    ],
    alt: "The presenter switches from a small inset to full screen. The inset changes position and shape, briefly disappears, then returns at the bottom left.",
    zh: {
      label: "摄像头布局",
      headline: "当前布局",
      description: "画中画",
      alt: "讲解者从左下角的小窗切到全屏，再以不同位置和形状的画中画出镜。画面短暂切至仅屏幕，最后回到左下角。"
    }
  }
];
