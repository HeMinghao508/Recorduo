(() => {
  "use strict";
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
  const reduce = matchMedia("(prefers-reduced-motion: reduce)");
  const tracks = window.recorduoScenes;
  const dialog = $("#screening");
  const screen = $(".screen");
  const element = (tag, className, parent, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text) node.textContent = text;
    parent.append(node);
    return node;
  };

  // English is also the static, script-free version. Only an explicit choice
  // overrides it. Private file previews may have storage disabled.
  const languageKey = "recorduo.language";
  const root = document.documentElement;
  try {
    if (localStorage.getItem(languageKey) === "zh-CN") root.lang = "zh-CN";
  } catch {}
  const tr = (en, zh) => root.lang === "zh-CN" ? (zh ?? en) : en;
  const shotName = index => tr("Shot ", "镜头 ") + index;
  const translations = [];
  function onLanguage(render) {
    translations.push(render);
    render();
  }

  // Only replace the direct text node. Keep the icons, emphasis, live values
  // and media elements in place when the visitor changes languages.
  for (const el of $$("[data-zh]")) {
    const text = [...el.childNodes].find(node => node.nodeType === Node.TEXT_NODE && node.data.trim());
    const en = text.data;
    onLanguage(() => { text.data = tr(en, el.dataset.zh); });
  }
  for (const attr of ["aria-label", "title", "alt", "content", "href"]) {
    for (const el of $$("[data-zh-" + attr + "]")) {
      const en = el.getAttribute(attr), zh = el.getAttribute("data-zh-" + attr);
      onLanguage(() => {
        const value = tr(en, zh);
        if (el.getAttribute(attr) !== value) el.setAttribute(attr, value);
      });
    }
  }

  // Endpoints are tangent to a straight edge with zero curvature. The two
  // symmetric cubics also share tangent and curvature at their middle join.
  function softRect(width, height, radius, nativeFrame = false) {
    const extent = r => Math.min(width / 2, height / 2, r * (nativeFrame ? 1.62 : 1.5));
    const [tl,tr,br,bl] = Array.isArray(radius) ? radius.map(extent) : Array(4).fill(extent(radius));
    function turn(x, y, dx, dy, r) {
      if (!r) return "";
      const point = (u, v) => (x + r * (u * dx - v * dy)).toFixed(3) + " " + (y + r * (u * dy + v * dx)).toFixed(3);
      if (nativeFrame) return "C" + [point(.4,0),point(.64,0),point(.82,.18),
        point(1,.36),point(1,.6),point(1,1)].join(" ");
      return "C" + [point(.37,0),point(.6,0),point(.8,.2),
        point(1,.4),point(1,.63),point(1,1)].join(" ");
    }
    return "M" + tl + " 0H" + (width-tr) + turn(width-tr,0,1,0,tr) +
      "V" + (height-br) + turn(width,height-br,0,1,br) +
      "H" + bl + turn(bl,height,-1,0,bl) + "V" + tl + turn(0,tl,0,-1,tl) + "Z";
  }
  // Use the video contour on engines without CSS superellipses. Observe only
  // box sizes, never transformed screen coordinates or animation frames.
  function installCurveFallback() {
    if (CSS.supports("corner-shape:superellipse(1.64)") ||
        !CSS.supports('clip-path:path("M0 0H1V1Z")')) return null;
    root.classList.add("path-corners");
    const clip = path => 'path("' + path + '")';
    const surfaces = ".topbar, .pointers, .rail-wrap, .lens-meter, .timeline, .playhead";
    const observer = new ResizeObserver(entries => {
      const changes = [];
      function trace(target, pseudo, property) {
        const style = getComputedStyle(target,pseudo);
        const w = parseFloat(style.width), h = parseFloat(style.height);
        if (!w || !h) return;
        const radii = ["TopLeft","TopRight","BottomRight","BottomLeft"].map(key => {
          const value = style["border" + key + "Radius"];
          return value.endsWith("%") ? Math.min(w,h) * parseFloat(value) / 100 : parseFloat(value);
        });
        const path = radii.some(Boolean) ? clip(softRect(w,h,radii)) : "none";
        changes.push([target,property,path]);
      }
      for (const {target} of entries) {
        if (target.matches(surfaces)) {
          trace(target,"::before","--before-outline");
          if (target.matches(".lens-meter")) trace(target,"::after","--after-outline");
        } else trace(target,null,"--box-outline");
      }
      for (const [target,key,value] of changes) target.style.setProperty(key,value);
    });
    function watch(target) {
      if (!target.matches(surfaces)) target.classList.add("curve-box");
      observer.unobserve(target);
      observer.observe(target,{box:"border-box"});
    }
    const controls = [
      surfaces, ".skip", ".lockup img", ".links", ".nav-toggle span", ".explore",
      ".chapters", ".chapters a", "#language-toggle", "#languages", "#languages button",
      ".brand-icon", ".download", ".editor", ".editor-bar img",
      ".editor-export", ".lens-panel", ".lens-name span", ".lens-measure span",
      ".lens-scales span", ".lens-list button", ".track-fit", ".thumbnails",
      ".thumbnails span", ".zoom-shot", ".canvas-scene", ".inspector", ".inspector button",
      ".segment", ".color-pair input", ".readout"
    ];
    for (const el of $$(controls.join(","))) watch(el);
    return watch;
  }
  let watchCurve;

  const corners = new ResizeObserver(entries => {
    for (const {target,contentRect: {width,height}} of entries) {
      if (!width || !height) continue;
      const shape = softRect(width, height, Math.max(13, Math.min(34, width * .033)));
      target.style.clipPath = 'path("' + shape + '")';
      if (target.style.clipPath) target.style.borderRadius = "0px";
    }
  });


  // Browser lazy-load distances can span several screens on a slow connection.
  // Reserve each box now but request only the artwork that is close to view.
  const upcoming = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      upcoming.unobserve(entry.target);
      for (const image of $$("img[data-src]",entry.target)) image.src = image.dataset.src;
    }
  }, {rootMargin:"340px 0px"});

  // A stable frame holds the still and the two decoders during a handoff.
  // The original is also the fallback for existing scenes without a stream manifest.
  const connection = navigator.connection;
  const limited = () => connection?.saveData || /2g/.test(connection?.effectiveType);
  const previews = new Set(["save","lite"]);
  const decoded = new WeakMap();
  // Some phones don't report network information. Estimate aggregate throughput
  // from the first same-origin transfers, excluding assets served from cache.
  function startupRate() {
    const loads = performance.getEntriesByType("resource").filter(item =>
      item.transferSize > 0 && /\/(?:styles\.css|scenes\.js|recorduo\.js|fonts\/manrope\.woff2|images\/recorduo\.png)(?:\?|$)/.test(item.name));
    const bytes = loads.reduce((sum,item) => sum + item.transferSize,0);
    if (bytes < 25000) return connection?.downlink || Infinity;
    const start = Math.min(...loads.map(item => item.startTime));
    const end = Math.max(...loads.map(item => item.responseEnd));
    return bytes * .008 / Math.max(end - start,1);
  }
  let measuredRate = startupRate();
  function mediaURL(clip, quality) {
    const ext = quality === "still" ? ".webp" : ".mp4";
    const hash = clip.stream?.[quality];
    if (hash) return "media/stream/" + clip.file + "-" + quality + "-" + hash + ext;
    return "media/" + clip.file + ext + (clip.revision ? "?v=" + encodeURIComponent(clip.revision) : "");
  }
  function decoder(frame, quality) {
    const video = element("video", "", frame);
    video.dataset.quality = quality;
    video.muted = video.defaultMuted = true;
    video.loop = video.playsInline = true;
    video.disablePictureInPicture = video.disableRemotePlayback = true;
    video.preload = "none";
    video.setAttribute("aria-hidden", "true");
    return video;
  }
  function releaseVideo(video) {
    const src = video.src;
    video.pause();
    video.removeAttribute("src");
    video.load();
    video.remove();
    if (src.startsWith("blob:")) URL.revokeObjectURL(src);
  }

  function createPlayer(clip, parent) {
    const frame = $(".media-frame",parent) || element("div","media-frame",parent);
    frame.style.setProperty("--ratio", (clip.width || 1920) / (clip.height || 1440));
    frame.setAttribute("role","img");
    frame.setAttribute("aria-label", tr(clip.alt, clip.zh?.alt));
    corners.observe(frame);
    const cover = $("img",frame) || element("img","",frame);
    cover.alt = "";
    const poster = mediaURL(clip,"still");
    cover.onerror = () => {
      cover.onerror = null;
      cover.src = mediaURL({...clip, stream:null},"still");
    };
    if (parent === screen || parent.parentElement === stage) {
      if (cover.getAttribute("src") !== poster) cover.src = poster;
    } else {
      cover.dataset.src = poster;
      upcoming.observe(frame);
    }

    const quality = clip.stream && location.protocol !== "file:" ? "lite" : "original";
    const video = decoder(frame,quality);
    const player = {clip,frame,video,playing:false,rate:0};
    const reveal = () => {
      if (player.video === video && video.readyState >= 2 && !video.classList.contains("visible")) {
        video.classList.add("visible");
      }
    };
    if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(reveal);
    // Also covers suspended frame callbacks in power-saving modes.
    video.addEventListener("playing", () => {
      requestAnimationFrame(() => requestAnimationFrame(reveal));
      planUpgrade(player);
    });
    video.addEventListener("loadedmetadata", () => {
      if (player.resumeAt != null) {
        video.currentTime = player.resumeAt;
        player.resumeAt = null;
      }
      player.onMetadata?.();
    });
    const measure = () => {
      if (player.rate || !previews.has(video.dataset.quality) || !video.buffered.length ||
          !video.duration || video.buffered.start(0) > .05 ||
          video.buffered.end(0) < video.duration - .06) return;
      const request = performance.getEntriesByName(video.currentSrc).at(-1);
      const ms = request?.duration || performance.now() - player.started;
      // Use observed Mbps, including latency. Hints can describe an older network.
      const bytes = video.dataset.quality === "save" ? clip.stream.saveBytes : clip.stream.bytes;
      if (request?.transferSize !== 0 && ms >= 40) measuredRate = bytes * .008 / ms;
      player.rate = Number.isFinite(measuredRate) ? measuredRate : 3;
      planUpgrade(player);
      scheduleCheck();
    };
    for (const ev of ["progress","canplaythrough","playing","suspend","timeupdate"]) video.addEventListener(ev,measure);
    video.addEventListener("error", async () => {
      if (video !== player.video || !frame.isConnected || !previews.has(video.dataset.quality)) return;
      player.resumeAt = video.currentTime;
      const preview = video.src;
      video.dataset.quality = "fallback";
      // A decoder that insists on byte ranges can still seek into a local Blob.
      try {
        const res = await fetch(preview);
        if (!res.ok || !res.headers.get("content-type")?.includes("video/mp4")) throw Error("No preview");
        const data = await res.blob();
        if (!frame.isConnected) return;
        video.src = URL.createObjectURL(data);
      } catch {
        if (!frame.isConnected) return;
        video.src = mediaURL(clip,"hd");
      }
      if (player.playing) play(video);
    });
    return player;
  }

  function warm(player) {
    const video = player.video;
    if (video.hasAttribute("src")) return;
    const cover = $("img[data-src]:not([src])",player.frame);
    if (cover) {
      upcoming.unobserve(player.frame);
      cover.src = cover.dataset.src;
    }
    video.preload = "auto";
    player.started = performance.now();
    const ready = decoded.get(player.clip);
    if (ready) {
      video.dataset.quality = ready.quality;
      video.src = URL.createObjectURL(ready.data);
      return;
    }
    if (video.dataset.quality === "lite" && player.clip.stream.save && (limited() || measuredRate < .26)) {
      video.dataset.quality = "save";
    }
    video.src = mediaURL(player.clip,video.dataset.quality);
  }
  function targetQuality(player) {
    if (decoded.has(player.clip)) return decoded.get(player.clip).quality;
    const speed = player.rate;
    if (limited() || speed < 1.6 || (connection?.effectiveType === "3g" && speed < 3)) return null;
    const width = player.frame.clientWidth;
    const smallDevice = (navigator.deviceMemory || 8) <= 2 || (navigator.hardwareConcurrency || 4) <= 2;
    const large = width >= 620 || width * devicePixelRatio >= 1344;
    return large && !smallDevice && speed >= 8 ? "original" : "hd";
  }
  function cancelUpgrade(player) {
    clearTimeout(player.timer);
    player.timer = 0;
    player.job?.abort();
    player.job = null;
  }
  function planUpgrade(player) {
    if (!player.playing || !previews.has(player.video.dataset.quality) || player.timer ||
        player.job || player.failed || !targetQuality(player)) return;
    player.timer = setTimeout(() => {
      player.timer = 0;
      const quality = targetQuality(player);
      if (player.playing && !player.video.paused && quality) upgrade(player,quality);
    },450);
  }
  // Pages may respond to a byte range with the entire MP4. Fetch once in the
  // background, then seek locally. Never change the src of the playing preview.
  async function upgrade(player,quality) {
    const job = new AbortController();
    player.job = job;
    const {signal} = job;
    const old = player.video;
    try {
      let data = decoded.get(player.clip)?.data;
      if (!data) {
        const res = await fetch(mediaURL(player.clip,quality),{signal,priority:"low"});
        if (!res.ok || !res.headers.get("content-type")?.includes("video/mp4")) throw Error("No video");
        data = await res.blob();
      }
      if (signal.aborted) return;
      const next = decoder(player.frame,quality);
      const timeout = setTimeout(fail,4000);
      signal.addEventListener("abort", () => {
        clearTimeout(timeout);
        releaseVideo(next);
      },{once:true});
      function fail() {
        if (signal.aborted) return;
        player.failed = true;
        cancelUpgrade(player);
        if (player.playing) play(old);
      }
      next.addEventListener("error",fail,{once:true});
      next.addEventListener("loadedmetadata", () => {
        if (signal.aborted) return;
        next.currentTime = old.currentTime;
        next.play().catch(fail);
      },{once:true});
      // Wait for a matching decoded frame. Keep both streams at their natural
      // speed, including while crossing a loop boundary or seeking the ruler.
      let corrections = 0;
      const align = () => {
        if (signal.aborted) return;
        if (old.seeking || next.seeking || next.readyState < 3 || old.readyState < 2 ||
            old.paused || next.paused) return waitFrame();
        const error = next.currentTime - old.currentTime;
        if (error < -.017 || error > .04) {
          if (++corrections > 4) return fail();
          next.currentTime = (old.currentTime + .025) % next.duration;
          return waitFrame();
        }
        clearTimeout(timeout);
        next.removeEventListener("error",fail);
        player.job = null;
        player.video = next;
        decoded.set(player.clip,{quality,data});
        if (player.draw) followFrames(player,player.draw);
        next.classList.add("visible");
        setTimeout(() => releaseVideo(old),160);
      };
      const waitFrame = () => next.requestVideoFrameCallback ?
        next.requestVideoFrameCallback(align) : requestAnimationFrame(align);
      next.addEventListener("playing",waitFrame,{once:true});
      next.preload = "auto";
      next.src = URL.createObjectURL(data);
    } catch {
      if (signal.aborted) return;
      player.failed = true;
      cancelUpgrade(player);
    }
  }

  // The editor and its time ruler share a single playhead.
  const topbar = $(".topbar");
  const editor = $(".editor");
  let scrubbing = false;
  const stage = $(".stage");
  const ruler = $(".ruler");
  const clock = $(".track-clock");
  const head = $(".playhead");
  const displayTime = t => [Math.floor(t / 60), Math.floor(t % 60)].map(n => String(n).padStart(2, "0")).join(":");
  const icon = id => '<svg aria-hidden="true"><use href="#' + id + '"/></svg>';
  const menu = $(".chapters");
  const chapter = (id, label, symbol) => {
    const link = element("a", "", menu);
    link.href = "#" + id;
    link.innerHTML = icon(symbol);
    const text = element("span", "", link);
    onLanguage(() => { text.textContent = label(); });
  };
  // Read-only zoom metadata. The playhead is driven by decoded video time.
  const timecode = t => {
    const cs = Math.round(t * 100);
    return displayTime(cs / 100) + "." + String(cs % 100).padStart(2,"0");
  };
  function populateTrack(clip, length) {
    const steps = Math.max(1, Math.ceil(length / 16));
    ruler.replaceChildren();
    ruler.style.setProperty("--tick", 100 * steps / (5 * length) + "%");
    for (let i = 0; i < length - .35; i += steps) {
      const tick = element("span", "", ruler, displayTime(i));
      tick.style.left = (i / length * 100) + "%";
    }
    const lane = $(".zoom-regions");
    lane.replaceChildren();
    for (const {start,end,scale} of clip.autoZoom || []) {
      const stop = Math.min(end,length);
      if (start < 0 || start >= stop) continue;
      const item = element("li","zoom-shot",lane);
      watchCurve?.(item);
      item.style.left = (100 * start / length) + "%";
      item.style.width = (100 * (stop - start) / length) + "%";
      const name = shotName(lane.childElementCount);
      item.setAttribute("aria-label", tr(
        name + ", " + timecode(start) + " to " + timecode(stop) + ", " + scale + "×, automatic",
        name + "，" + timecode(start) + " 至 " + timecode(stop) + "，" + scale + " 倍，自动"));
      const label = element("span","zoom-title",item);
      label.innerHTML = icon("zoom-shot");
      label.append(name + " ");
      const meta = element("span","zoom-meta",item);
      meta.innerHTML = icon("zoom-lens");
      meta.append(scale + "×");
      meta.insertAdjacentHTML("beforeend",icon("zoom-auto"));
      meta.append(tr(" Auto", " 自动"));
    }
    lane.hidden = !lane.childElementCount;
  }

  // Drive the editor playhead and short layout cues from displayed frames.
  function followFrames(player, draw) {
    player.draw = draw;
    const video = player.video;
    if (!video.requestVideoFrameCallback) {
      video.addEventListener("timeupdate", () => { if (video === player.video) draw(video.currentTime); });
      return;
    }
    const frame = (_, info) => {
      if (video !== player.video) return;
      draw(info.mediaTime);
      video.requestVideoFrameCallback(frame);
    };
    video.requestVideoFrameCallback(frame);
  }

  const players = tracks.map((clip, index) => {
    const lead = index === 0;
    const anchor = "demo-" + clip.id;
    const copy = key => tr(clip[key], clip.zh?.[key]);
    chapter(anchor, () => copy("label"), clip.icon || "play");
    if (lead) chapter("cursor", () => tr("Custom cursors", "自定义光标"), "pointer");
    let container = stage;
    if (lead) {
      editor.id = anchor;
    } else {
      container = clip.mount ? document.getElementById(clip.mount) : element("section", "story", $(".films"));
      if (!clip.mount) container.id = clip.id;
      if (clip.heading) {
        const header = element("div", "chapter-head", container);
        const eyebrow = element("span", "eyebrow", header);
        eyebrow.innerHTML = icon(clip.icon || "play");
        const label = element("span", "", eyebrow);
        const heading = element("h2", "", header);
        onLanguage(() => {
          label.textContent = copy("label");
          heading.textContent = copy("heading");
        });
        if (clip.summary) {
          const text = element("p", "", header);
          const emphasis = element("strong", "", text);
          const detail = element("span", "", text);
          onLanguage(() => {
            const [first, second = ""] = copy("summary").split("\n");
            emphasis.textContent = first;
            detail.textContent = second ? tr(" ", "") + second : "";
          });
        }
      }
    }
    if (!lead) element("span", "story-target", container).id = anchor;
    const article = lead ? $(".demo",container) : element("article", "demo", container);
    article.style.setProperty("--ratio", (clip.width || 1920) / (clip.height || 1440));
    article.setAttribute("aria-labelledby", anchor + "-title");
    const player = createPlayer(clip, article);
    const caption = element("div", "caption " + clip.corner, article);
    const mist = element("div","caption-mist",caption);
    mist.setAttribute("aria-hidden","true");
    for (let i = 0; i < 4; i++) element("i","",mist);
    const lines = element("div","caption-copy",caption);
    const title = element(lead ? "h2" : "h3", "", lines);
    title.id = anchor + "-title";
    const note = element("p", "", lines);
    let lastPhrase, description;
    function updateCaption(t) {
      let phrase = description;
      for (const [time, en, zh] of clip.cues || []) {
        if (time > t) break;
        phrase = tr(en, zh);
      }
      if (phrase === lastPhrase) return;
      note.textContent = lastPhrase = phrase;
      if (!reduce.matches && !scrubbing) note.animate([{opacity:.76}, {opacity:1}], {duration:180});
    }
    const expand = element("button", "expand", article);
    onLanguage(() => {
      const label = copy("label");
      player.frame.setAttribute("aria-label", copy("alt"));
      title.textContent = copy("headline") || label;
      description = copy("description") || "";
      updateCaption(player.video.currentTime);
      expand.setAttribute("aria-label", tr("Watch from the start: " + label, "从头单独观看" + label));
    });
    expand.setAttribute("aria-haspopup", "dialog");
    expand.onclick = () => startScreening(clip);
    if (lead) {
      editor.style.setProperty("--ratio", player.frame.style.getPropertyValue("--ratio"));
      // Keep the beginning and end visible even when narrow layouts omit alternate frames.
      const film = $(".thumbnails");
      for (let i = 0; i < 18; i++) {
        element("i","",film).style.backgroundPositionX = (100 * i / 17) + "%";
      }
      const scrub = $(".scrub");
      const [reading, total] = $$("time", clock);
      const duration = () => player.video.duration || clip.duration;
      const shots = clip.autoZoom || [];
      const lensPanel = $(".lens-panel");
      const lensName = $(".lens-name b");
      const lensScale = $(".lens-measure span");
      const presets = $$(".lens-scales span");
      const lensButtons = shots.map(({start,end,scale},index) => {
        const button = element("button","",$(".lens-list"));
        const group = element("span","",button);
        const title = element("b","",group);
        title.innerHTML = icon("zoom-shot");
        const name = element("span", "", title);
        element("small","",group,timecode(start) + " – " + timecode(end));
        element("strong","",button,scale + "×");
        onLanguage(() => {
          name.textContent = shotName(index + 1);
          button.setAttribute("aria-label", tr("Jump to shot " + (index+1) + ", auto zoom " + scale + "×",
            "跳转到镜头 " + (index+1) + "，自动 " + scale + " 倍"));
        });
        button.onclick = () => seek(start);
        return button;
      });
      lensPanel.hidden = !shots.length;
      let highlighted, previousShot;
      function updateLens(t) {
        if (!shots.length) return;
        const active = shots.findIndex(shot => t >= shot.start && t < shot.end);
        const selected = active >= 0 ? active : Math.max(0,shots.findLastIndex(shot => t >= shot.start));
        if (highlighted !== active) {
          highlighted = active;
          $$(".zoom-shot").forEach((block,i) => block.classList.toggle("at-head",i===active));
        }
        if (selected === previousShot) return;
        previousShot = selected;
        const scale = shots[selected].scale;
        lensName.textContent = shotName(selected+1);
        lensScale.textContent = scale + "×";
        $(".lens-meter").style.setProperty("--percent",100 * (scale-1) / 9 + "%");
        for (const preset of presets) {
          const chosen = preset.textContent === scale + "×";
          if (preset.classList.contains("chosen") === chosen) continue;
          preset.classList.toggle("chosen",chosen);
          watchCurve?.(preset);
        }
        lensButtons.forEach((button,i) => button.setAttribute("aria-current",String(i===selected)));
      }
      const draw = t => {
        if (scrubbing) return;
        const end = duration();
        if (!end) return;
        updateLens(t);
        updateCaption(t);
        head.style.left = (100 * t / end) + "%";
        scrub.value = t;
        const time = timecode(t);
        if (reading.textContent !== time) reading.textContent = time;
      };
      const buildTrack = () => {
        const length = duration();
        if (!length) return;
        scrub.max = length;
        total.textContent = timecode(length);
        populateTrack(clip,length);
        $(".thumbnails em").textContent = length.toFixed(2) + "s　·　1×";
        highlighted = undefined;
        updateLens(player.video.currentTime);
      };
      onLanguage(() => {
        previousShot = undefined;
        buildTrack();
      });
      player.onMetadata = buildTrack;
      followFrames(player, draw);
      // Only the ruler and explicit shot navigation can seek. Scrolling never seeks.
      function finishDrag() {
        if (!scrubbing) return;
        scrubbing = false;
        refreshPlayback();
      }
      scrub.addEventListener("pointerdown", e => {
        scrub.setPointerCapture(e.pointerId);
        scrubbing = true;
        setPlaying(player,false);
      });
      for (const type of ["pointerup","pointercancel","lostpointercapture","blur"]) scrub.addEventListener(type, finishDrag);
      function seek(t) {
        updateLens(t);
        updateCaption(t);
        scrub.value = t;
        head.style.left = (100 * t / Number(scrub.max)) + "%";
        reading.textContent = timecode(t);
        warm(player);
        if (!player.video.readyState) player.resumeAt = t;
        else player.video.currentTime = t;
      }
      scrub.addEventListener("input", () => seek(Number(scrub.value)));
      $(".track-fit").onclick = () => startScreening(clip);
    }
    if (clip.cues && !lead) followFrames(player, updateCaption);
    return player;
  });

  const explore = $(".explore");
  const hamburger = $(".nav-toggle");
  const languagePicker = $(".language-picker");
  const languageToggle = $("#language-toggle");
  const languages = $("#languages");
  const choices = $$("button", languages);
  const small = matchMedia("(max-width: 740px)");
  function setNav(open, more, showLanguages = false) {
    if (small.matches) more = open;
    else open = false;
    hamburger.setAttribute("aria-expanded", String(open));
    explore.setAttribute("aria-expanded", String(more));
    languageToggle.setAttribute("aria-expanded", String(showLanguages));
    languages.hidden = !showLanguages;
    topbar.classList.toggle("unfold", open || more || showLanguages);
    $(".links").classList.toggle("shown", open);
    menu.hidden = !more;
  }
  function switchLanguage(next) {
    setNav(false, false);
    languageToggle.focus({preventScroll:true});
    if (next === root.lang) return;
    // Keep the section in view if the translated paragraphs wrap differently.
    const anchor = $$(".editor, .powered, .cursor-demo, .story, .recording, .canvas, .answers, footer")
      .find(el => {
        const rect = el.getBoundingClientRect();
        return rect.top < innerHeight / 2 && rect.bottom > 68;
      });
    const before = anchor?.getBoundingClientRect().top;
    root.lang = next;
    for (const render of translations) render();
    try { localStorage.setItem(languageKey, next); } catch {}
    if (anchor && scrollY > 0) {
      const delta = anchor.getBoundingClientRect().top - before;
      if (delta) window.scrollBy({top:delta, behavior:"instant"});
    }
    refreshPlayback();
  }
  for (const button of choices) {
    onLanguage(() => button.setAttribute("aria-pressed", String(button.lang === root.lang)));
    button.onclick = () => switchLanguage(button.lang);
  }
  languagePicker.hidden = false;
  languageToggle.onclick = event => {
    setNav(false, false, languages.hidden);
    if (!event.detail && !languages.hidden) {
      choices.find(button => button.lang === root.lang).focus({preventScroll:true});
    }
  };
  explore.onclick = () => setNav(false, menu.hidden);
  hamburger.onclick = event => {
    setNav(menu.hidden, false);
    if (!event.detail && !menu.hidden) menu.querySelector("a").focus({preventScroll:true});
  };
  small.addEventListener("change", () => setNav(false, false));
  document.addEventListener("click", e => {
    if (!topbar.contains(e.target) || e.target.closest("a")) setNav(false, false);
  });
  document.addEventListener("focusin", e => {
    if (!topbar.contains(e.target) || (!languages.hidden && !languagePicker.contains(e.target)) ||
        (!menu.hidden && languagePicker.contains(e.target))) setNav(false, false);
  });
  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && (!menu.hidden || !languages.hidden)) {
      const trigger = !languages.hidden ? languageToggle : small.matches ? hamburger : explore;
      setNav(false, false);
      trigger.focus({preventScroll:true});
    }
  });

  // One playing clip. Preload at most the closest neighbour when the visible
  // preview is buffered. Scrolling never rewinds the current frame.
  let current = null, enlarged = null, queued = false;
  function chooseVideo() {
    queued = false;
    const height = window.innerHeight;
    const top = topbar.getBoundingClientRect().bottom + 4;
    const available = height - top;
    const ahead = Math.min(500, height * .55);
    let nearest = null, shortest = Infinity, neighbour = null, gap = ahead;
    if (available > 0 && !document.hidden && !dialog.open && !reduce.matches) {
      for (const player of players) {
        const rect = player.frame.getBoundingClientRect();
        if (!rect.height || rect.top > height + ahead || rect.bottom < top - ahead) continue;
        const visible = Math.min(rect.bottom, height) - Math.max(top, rect.top);
        const fraction = visible / Math.min(rect.height, available);
        const active = current === player;
        if (fraction < (active ? .14 : .32)) {
          if (!player.video.hasAttribute("src") && -visible < gap) {
            neighbour = player;
            gap = -visible;
          }
          continue;
        }
        const distance = Math.abs((rect.top + rect.bottom - height - top) / 2) - (active ? 28 : 0);
        if (distance < shortest) {
          nearest = player;
          shortest = distance;
        }
      }
    }
    topbar.classList.toggle("raised", scrollY > 18);
    if (nearest !== current) {
      current = nearest;
      sync();
    }
    if (neighbour && !limited() && (measuredRate >= .26 || gap < 80) &&
        (!current || (gap < 160 && (current.rate || decoded.has(current.clip))))) warm(neighbour);
  }
  function scheduleCheck() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(chooseVideo);
  }
  function play(video) {
    if (video?.paused) video.play().catch(() => { /* Retain the visible still on autoplay denial. */ });
  }
  function setPlaying(player, active) {
    player.playing = active;
    if (active) {
      warm(player);
      play(player.video);
      planUpgrade(player);
    } else {
      cancelUpgrade(player);
      player.video.pause();
    }
  }
  function sync() {
    for (const player of players) {
      setPlaying(player, player === current && !reduce.matches && !document.hidden && !dialog.open && !scrubbing);
    }
    if (enlarged) setPlaying(enlarged,dialog.open && !document.hidden);
  }
  let lastLink = connection?.effectiveType;
  connection?.addEventListener("change", () => {
    const recovered = lastLink !== "4g" && connection.effectiveType === "4g" && connection.downlink >= 2;
    lastLink = connection.effectiveType;
    if (recovered) measuredRate = connection.downlink;
    for (const player of [...players,enlarged]) {
      if (!player) continue;
      if (recovered && player.rate) {
        player.rate = measuredRate;
        player.failed = false;
      }
      if (!player.playing) continue;
      if (!targetQuality(player)) cancelUpgrade(player);
      else planUpgrade(player);
    }
  });

  function initMarquee() {
    const viewport = $(".logo-viewport");
    const track = $(".logo-track", viewport);
    const run = $(".technology-list", track);
    const duplicate = run.cloneNode(true);
    duplicate.setAttribute("aria-hidden", "true");
    duplicate.removeAttribute("aria-label");
    duplicate.removeAttribute("data-zh-aria-label");
    run.after(duplicate);

    // One cycle is one copy of the list. Scrub the same animation that drives
    // the automatic motion, so either edge wraps without a snap on release.
    const cycle = 1000;
    const loop = track.animate([
      {transform:"translate3d(0,0,0)"}, {transform:"translate3d(-50%,0,0)"}
    ], {duration:cycle, iterations:Infinity, easing:"linear"});
    loop.pause();
    let width = 0, visible = false, drag = null;
    function update() {
      if (visible && width && !drag && !reduce.matches && !document.hidden && !dialog.open) loop.play();
      else loop.pause();
    }
    function shift(pixels) {
      const next = loop.currentTime + pixels * cycle / width;
      loop.currentTime = (next % cycle + cycle) % cycle;
    }
    function finish(event) {
      if (!drag || (event.pointerId != null && event.pointerId !== drag.id)) return;
      const id = drag.id;
      drag = null;
      viewport.classList.remove("dragging");
      if (viewport.hasPointerCapture(id)) viewport.releasePointerCapture(id);
      update();
    }
    viewport.addEventListener("pointerdown", event => {
      if (reduce.matches || !width || drag || !event.isPrimary || event.button !== 0) return;
      viewport.setPointerCapture(event.pointerId);
      drag = {id:event.pointerId, x:event.clientX};
      viewport.classList.add("dragging");
      update();
    });
    viewport.addEventListener("pointermove", event => {
      if (drag?.id !== event.pointerId) return;
      shift(drag.x - event.clientX);
      drag.x = event.clientX;
    });
    for (const type of ["pointerup","pointercancel","lostpointercapture"]) viewport.addEventListener(type,finish);
    window.addEventListener("blur",finish);
    viewport.addEventListener("keydown", event => {
      if (reduce.matches || !width || !["ArrowLeft","ArrowRight"].includes(event.key)) return;
      event.preventDefault();
      shift((event.key === "ArrowLeft" ? -1 : 1) * Math.min(220, viewport.clientWidth * .45));
    });
    function motionPreference(event) {
      finish(event);
      viewport.tabIndex = reduce.matches ? -1 : 0;
      if (reduce.matches) loop.currentTime = 0;
      update();
    }
    reduce.addEventListener("change",motionPreference);
    motionPreference(reduce);
    new ResizeObserver(([entry]) => {
      width = entry.borderBoxSize?.[0]?.inlineSize || run.getBoundingClientRect().width;
      if (width) loop.updatePlaybackRate(42 / width);
      update();
    }).observe(run);
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      update();
    }).observe(viewport);
    document.addEventListener("visibilitychange",update);
    dialog.addEventListener("close",update);
    dialog.addEventListener("toggle",update);
  }
  initMarquee();
  upcoming.observe($(".logo-viewport"));
  upcoming.observe($(".pointers"));

  window.addEventListener("scroll", scheduleCheck, {passive:true});
  window.addEventListener("resize", scheduleCheck);
  new ResizeObserver(scheduleCheck).observe($("main"));
  function refreshPlayback() {
    chooseVideo();
    sync();
  }
  document.addEventListener("visibilitychange", refreshPlayback);
  window.addEventListener("pageshow", refreshPlayback);
  reduce.addEventListener("change", refreshPlayback);
  document.addEventListener("pointerdown", sync, {passive:true});


  // Use fixed cell centers for hit testing, so magnifying the Dock never
  // moves the pointer's target. Distribute extra width around the center.
  function initCursorDock() {
    const dock = $(".pointers");
    const icons = $$("img", dock);
    let frame = 0, pointerX;
    function magnify(index) {
      if (reduce.matches) return;
      const growth = icons.map((_, i) => {
        const distance = Math.min(1, Math.abs(index - i) / 2.24);
        return .245 * (1 + Math.cos(Math.PI * distance));
      });
      const total = growth.reduce((sum, amount) => sum + amount, 0);
      let x = -total / 2;
      dock.classList.add("tracking");
      dock.style.setProperty("--shelf", .82 + total / 6.3);
      icons.forEach((icon, i) => {
        icon.style.setProperty("--dock-x", (x + growth[i] / 2) * 100 + "%");
        icon.style.setProperty("--dock-scale", 1 + growth[i]);
        x += growth[i];
      });
    }
    function track(event) {
      if (reduce.matches) return;
      pointerX = event.clientX;
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        const {left, width} = dock.getBoundingClientRect();
        const index = (icons.length - 1) / 2 + ((pointerX - left) / width - .5) * 6.3;
        magnify(Math.max(0, Math.min(icons.length - 1, index)));
      });
    }
    function reset() {
      cancelAnimationFrame(frame);
      frame = 0;
      dock.classList.remove("tracking");
      dock.style.removeProperty("--shelf");
      for (const icon of icons) {
        icon.style.removeProperty("--dock-x");
        icon.style.removeProperty("--dock-scale");
      }
    }
    dock.addEventListener("pointermove", track, {passive:true});
    dock.addEventListener("pointerdown", e => {
      if (e.pointerType !== "mouse") dock.setPointerCapture(e.pointerId);
      track(e);
    });
    dock.addEventListener("pointerup", e => { if (e.pointerType !== "mouse") reset(); });
    dock.addEventListener("pointerleave", reset);
    dock.addEventListener("pointercancel", reset);
    dock.addEventListener("focusin", e => {
      if (e.target.matches(":focus-visible")) magnify(icons.indexOf(e.target));
    });
    dock.addEventListener("focusout", reset);
    reduce.addEventListener("change", reset);
    window.addEventListener("blur", reset);
  }
  initCursorDock();

  // Arm only offscreen sections. Never hide a heading after it becomes visible.
  function initEntrances() {
    if (reduce.matches) return;
    const hint = $(".slider-hint svg");
    const entrances = new IntersectionObserver((entries, observer) => {
      for (const {target, isIntersecting, boundingClientRect} of entries) {
        if (!isIntersecting) continue;
        observer.unobserve(target);
        if (target === hint) {
          hint.classList.add("in-view");
          continue;
        }
        // On long jumps and anchor navigation show the destination immediately.
        if (boundingClientRect.top >= innerHeight - 96) target.classList.add("fade-in");
        target.classList.remove("awaiting-entry");
      }
    }, {rootMargin:"72px 0px 56px"});
    const below = $$(".chapter-head, .pointers, .answers h2")
      .filter(el => el.getBoundingClientRect().top >= innerHeight);
    for (const el of below) {
      el.classList.add("awaiting-entry");
      entrances.observe(el);
    }
    entrances.observe(hint);
  }

  // Opening a demo always starts that file at its first frame. No playlist.
  function startScreening(clip) {
    if (dialog.open || !clip) return;
    dialog.setAttribute("aria-label", tr(clip.label + " demo", (clip.zh?.label || clip.label) + "演示"));
    enlarged = createPlayer(clip, screen);
    dialog.showModal();
    sync();
  }
  $(".exit").onclick = () => dialog.close();
  dialog.addEventListener("click", event => {
    if (event.target === screen || event.target === dialog) dialog.close();
  });
  dialog.addEventListener("close", () => {
    if (enlarged) {
      setPlaying(enlarged,false);
      corners.unobserve(enlarged.frame);
      releaseVideo(enlarged.video);
      enlarged.frame.remove();
      enlarged = null;
    }

    refreshPlayback();
  });

  // CanvasStyle / physicalFalloff in native/crates/gpu/src/device/canvas.{rs,hlsl}.
  // Use the same 960px light field and 1080px short-side units as Recorduo.
  // Only alpha varies. The browser interpolates this mask over the current wallpaper.
  function drawPhysicalShadow(image, state, w, h) {
    const {data,width,height} = image;
    const unit = Math.min(w,h) / 1080;
    const stepX = w / width, stepY = h / height;
    const fit = .5 - state.margin / 100;
    const r = Math.min(state.radius * unit, Math.min(w,h) * fit / 1.62);
    const ex = w * fit - r, ey = h * fit - r;
    const overlap = 2 * Math.max(stepX,stepY) + .05 * r;
    const softness = state.softness / 100;
    const reach = unit * Math.max(12, state.length * (1 + .8 * softness));
    const contact = 12 * unit;
    const angle = Math.PI * state.angle / 180;
    const lightX = -Math.sin(angle), lightY = Math.cos(angle);
    const density = 255 * .60 * state.strength / 100;
    const clamp = value => Math.max(0,Math.min(1,value));
    function tangentSin(x,y,dx,dy) {
      const d2 = x*x + y*y;
      const tangent = Math.sqrt(Math.max(0,d2 - r*r));
      return (r*(x*dx + y*dy) + tangent*(x*dy - y*dx)) / Math.max(.0001,d2);
    }
    data.fill(0);
    if (!density) return;
    // Skip the hidden centre of the frame and all cells beyond the falloff.
    const left = Math.max(0,Math.floor((w/2 - ex - r - reach) / stepX));
    const top = Math.max(0,Math.floor((h/2 - ey - r - reach) / stepY));
    for (let j=top; j<height-top; j++) {
      const py = (j+.5)*stepY - h/2;
      const qy = Math.abs(py) - ey;
      const dy = py < 0 ? -lightY : lightY;
      const inner = qy < r - overlap ? Math.min(ex,ex + r - overlap) : 0;
      const skip = Math.ceil((w/2 - inner)/stepX - .5);
      for (let i=left; i<width-left; i++) {
        if (i === skip && inner > 0) i = width - skip;
        if (i >= width-left) break;
        const px = (i+.5)*stepX - w/2;
        const qx = Math.abs(px) - ex;
        const x = Math.max(qx,0), y = Math.max(qy,0);
        const distance = Math.sqrt(x*x + y*y) - r;
        if (distance >= reach || distance < -overlap) continue;
        const dx = px < 0 ? -lightX : lightX;
        const t = Math.max(0,distance) / reach;
        const spread = (.095 + .45*t*t) * softness;
        if (distance >= contact && ((qx > r && dx < -spread) || (qy > r && dy < -spread))) continue;
        const a = tangentSin(qy > r || qx <= 0 ? qx + 2*ex : qx, qy, dx, dy);
        const b = tangentSin(qx > r || qy <= 0 ? qy + 2*ey : qy, qx, dy, dx);
        const u = clamp(.5 + .5 * Math.min(a,b) / spread);
        const blocked = u*u*(3-2*u);
        const near = clamp(1 - distance / contact);
        const opacity = (1-t)*(1-t) * (.24*near*near*(1-blocked) + blocked);
        data[(j*width+i)*4+3] = Math.round(density * opacity);
      }
    }
  }

  // Local canvas preview. No uploads, native recording or project edits.
  function initCanvas() {
    const panel = $(".inspector");
    const scene = $(".canvas-scene");
    const composition = $(".composition");
    const paper = $(".paper");
    const dial = $(".dial", panel);
    const credit = $(".wallpaper-credit");
    const stock = {
      deepsea:["Deep Sea","深海"], midnight:["Midnight","夜幕"], bluesilk:["Blue Silk","蓝绸"],
      aurora:["Aurora","极光"], daybreak:["Daybreak","晨光"], sunrise:["Sunrise","暖阳"],
      afterglow:["Afterglow","晚霞"], nightdunes:["Night Dunes","月沙"],
      violetvale:["Violet Vale","紫谷"], rosemist:["Rose Mist","粉雾"]
    };
    const presets = [
      ["6047DF","FD9887"], ["1B3266","5ABFFF"], ["112D2A","91D7B4"], ["224599","F593D1"],
      ["F27166","FFCF75"], ["432172","908CFF"], ["181818","606065"], ["C2CEE2","F4E7E1"],
      ["226E77","B8E1EC"], ["782341","FA9587"], ["F8C4CD","AEACFF"], ["483E37","B59975"]
    ].map(pair => pair.map(hex => "#" + hex));
    const gradient = (from,to) => "linear-gradient(140deg," + from + "," + to + ")";
    const defaults = {
      paper:"wallpaper", wallpaper:"deepsea", from:presets[0][0], to:presets[0][1],
      margin:6.7, radius:24, shade:"ordinary", strength:55, length:96, softness:100, angle:333
    };
    const state = {...defaults, wallpaper:"daybreak", margin:6, radius:15,
      shade:"physical", strength:76, length:35, softness:192, angle:317};
    const file = $("#paper-file");
    const note = $(".import-note");
    const add = $(".add-paper");
    const pick = (button,on) => button.setAttribute("aria-pressed",String(on));
    const options = key => $$("[data-" + key + "]",panel);
    const select = key => options(key).forEach(button => pick(button,button.dataset[key] === state[key]));
    for (const key of ["paper","shade"]) {
      for (const button of options(key)) {
        button.onclick = () => {
          state[key] = button.dataset[key];
          note.textContent = "";
          if (key === "paper") background();
          else refreshSettings();
        };
      }
    }

    // An imported image stays in the browser and can be swapped with a preset.
    let localURL, custom, revision = 0, canvasReady = false;
    function describeSwatch(button) {
      const key = button.dataset.wallpaper;
      const name = key === "custom" ? tr("My image","我的图片") : tr(...stock[key]);
      button.title = key === "custom" ? name : name + tr(" · Apple macOS wallpaper"," · Apple macOS 壁纸");
      button.setAttribute("aria-label",name);
    }
    function swatch(key,url) {
      const button = document.createElement("button");
      if (canvasReady) button.style.backgroundImage = 'url("' + url + '")';
      else button.dataset.image = url;
      button.dataset.wallpaper = key;
      describeSwatch(button);
      button.onclick = () => {
        state.wallpaper = key;
        note.textContent = "";
        background();
      };
      add.before(button);
      watchCurve?.(button);
      return button;
    }
    for (const key of Object.keys(stock)) swatch(key,"images/" + key + ".webp");
    const importError = () => tr("This image couldn’t be opened. Try another file.","这张图片无法打开，请换一张。");
    add.onclick = () => file.click();
    file.onchange = async () => {
      const image = file.files[0];
      if (!image) return;
      file.value = "";
      const ticket = ++revision;
      const next = URL.createObjectURL(image);
      const probe = new Image();
      probe.src = next;
      try {
        await probe.decode();
        if (ticket !== revision) return;
        if (localURL) URL.revokeObjectURL(localURL);
        localURL = next;
        custom?.remove();
        custom = swatch("custom",next);
        state.wallpaper = "custom";
        note.textContent = "";
        background();
      } catch {
        if (ticket === revision) note.textContent = importError();
      } finally {
        if (next !== localURL) URL.revokeObjectURL(next);
      }
    };

    const blends = presets.map(([from,to],index) => {
      const button = element("button","",$(".blends"));
      button.title = from + " → " + to;
      onLanguage(() => button.setAttribute("aria-label",tr("Gradient ","渐变 ") + (index + 1)));
      button.style.backgroundImage = gradient(from,to);
      button.onclick = () => {
        Object.assign(state,{from,to});
        background();
      };
      return button;
    });
    const colors = ["from","to"].map(key => {
      const row = element("div","color-pair",$(".colors"));
      const label = element("span","",row);
      const picker = element("input","",row);
      picker.type = "color";
      const hex = element("input","",row);
      hex.type = "text";
      hex.maxLength = 7;
      hex.spellcheck = false;
      picker.oninput = () => {
        state[key] = picker.value.toUpperCase();
        background();
      };
      hex.onchange = () => {
        if (/^#?[a-f\d]{6}$/i.test(hex.value)) state[key] = "#" + hex.value.slice(-6).toUpperCase();
        background();
      };
      hex.onkeydown = e => { if (e.key === "Enter") hex.blur(); };
      return () => {
        row.hidden = key === "to" && state.paper !== "gradient";
        const title = state.paper === "solid" ? tr("Color","颜色") :
          key === "from" ? tr("Start","起点") : tr("End","终点");
        label.textContent = title;
        picker.setAttribute("aria-label",title + tr(" picker","颜色选择器"));
        hex.setAttribute("aria-label",title + tr(" hex value","色值"));
        picker.value = hex.value = state[key];
      };
    });
    function background() {
      select("paper");
      select("wallpaper");
      $(".swatches").hidden = state.paper !== "wallpaper";
      $(".blends").hidden = state.paper !== "gradient";
      $(".colors").hidden = !["solid","gradient"].includes(state.paper);
      blends.forEach((button,i) => pick(button,state.from === presets[i][0] && state.to === presets[i][1]));
      colors.forEach(update => update());
      const preset = stock[state.wallpaper];
      credit.hidden = state.paper !== "wallpaper" || !preset;
      if (!credit.hidden) $(".wallpaper-name",credit).textContent = tr(...preset);
      if (!canvasReady) return;
      const src = tr(frame.dataset.src,frame.dataset.zhSrc);
      if (frame.getAttribute("src") !== src) frame.src = src;
      const blur = state.paper === "blur";
      const url = state.wallpaper === "custom" ? localURL : "images/" + state.wallpaper + ".webp";
      paper.classList.toggle("defocus",blur);
      paper.style.backgroundColor = state.from;
      paper.style.backgroundImage = {
        solid:"none", blur:'url("' + frame.getAttribute("src") + '")', gradient:gradient(state.from,state.to),
        wallpaper:'url("' + url + '")'
      }[state.paper];
    }

    const frame = $("img",composition);
    const mask = $(".shadow-field",scene);
    let context, light;
    const w = Number(frame.getAttribute("width")), h = Number(frame.getAttribute("height"));
    let sceneWidth = 0, sceneHeight = 0;
    let drawPending = false, lastLight;
    function paint() {
      if (!canvasReady || drawPending) return;
      drawPending = true;
      requestAnimationFrame(() => {
        drawPending = false;
        const physical = state.shade === "physical";
        if (!sceneWidth || !sceneHeight) return;
        const unit = Math.min(sceneWidth,sceneHeight) / 1080;
        const radius = unit * state.radius;
        composition.style.setProperty("--pad",state.margin + "%");
        composition.style.setProperty("--radius",radius + "px");
        const size = 1 - 2 * state.margin / 100;
        const path = softRect(sceneWidth*size,sceneHeight*size,radius,true);
        frame.style.clipPath = radius ? 'path("' + path + '")' : "none";
        const amount = state.strength / 100;
        mask.hidden = !physical || amount === 0;
        if (physical) {
          composition.style.boxShadow = "none";
          const key = [state.margin,state.radius,state.angle,state.strength,state.length,state.softness].join(":");
          if (amount && lastLight !== key) {
            drawPhysicalShadow(light,state,w,h);
            context.putImageData(light,0,0);
            lastLight = key;
          }
        } else {
          // Ordinary shadows use the two Gaussian passes (sigma 30 and 6).
          const pass = (shift,sigma,alpha) =>
            "0 " + shift*unit + "px " + 2*sigma*unit + "px rgb(0 0 0 / " + alpha*amount + ")";
          composition.style.boxShadow = pass(19,30,.69) + "," + pass(3,6,.50);
        }
      });
    }
    new ResizeObserver(([entry]) => {
      sceneWidth = entry.contentRect.width;
      sceneHeight = entry.contentRect.height;
      paint();
    }).observe(scene);

    function control(key,labels,min,max,step,unit) {
      const light = !["margin","radius"].includes(key);
      const row = element("div","control-row",$(light ? ".light-settings .rows" : ".layout-controls .rows"));
      const line = element("div","slider-line",row);
      const name = element("label","",line);
      const readout = element("label","readout",line);
      const number = element("input","",readout);
      const track = element("div","rail-wrap",row);
      const rail = element("input","rail",track);
      number.type = "number";
      number.inputMode = step < 1 ? "decimal" : "numeric";
      rail.type = "range";
      rail.id = name.htmlFor = "canvas-" + key;
      if (key === "margin") rail.setAttribute("aria-describedby", "slider-hint");
      onLanguage(() => {
        name.textContent = tr(...labels);
        number.setAttribute("aria-label",name.textContent + tr(" value","数值"));
      });
      element("span","",readout,unit === "px" ? "\u00a0px" : unit);
      for (const input of [number,rail]) Object.assign(input,{min,max,step});
      function show() {
        const value = state[key];
        row.hidden = light && key !== "strength" && state.shade !== "physical";
        number.value = rail.value = value;
        number.style.setProperty("--digits",(String(value).length + .26) + "ch");
        rail.setAttribute("aria-valuetext",value + unit);
        track.style.setProperty("--filled",100 * (value - min) / (max - min) + "%");
      }
      rail.oninput = () => {
        state[key] = rail.valueAsNumber;
        show();
        paint();
      };
      rail.ondblclick = () => {
        rail.value = defaults[key];
        rail.oninput();
      };
      number.onchange = () => {
        if (Number.isFinite(number.valueAsNumber)) rail.value = number.value;
        rail.oninput();
      };
      number.onblur = show;
      number.onkeydown = e => { if (e.key === "Enter") number.blur(); };
      return show;
    }
    const rows = [
      control("margin",["Padding","留白"],0,28,.1,"%"), control("radius",["Corner radius","圆角"],0,108,1,"px"),
      control("strength",["Strength","强度"],0,100,1,"%"), control("length",["Length","长度"],0,240,1,"px"),
      control("softness",["Softness","柔度"],10,200,1,"%")
    ];
    for (let i=0; i<24; ++i) element("b","",dial).style.transform = "rotate(" + i*15 + "deg)";
    function turn(degrees) {
      state.angle = degrees;
      dial.style.setProperty("--angle",degrees + "deg");
      dial.setAttribute("aria-valuenow",degrees);
      dial.setAttribute("aria-valuetext",degrees + "°");
      $("span",dial).textContent = degrees + "°";
      paint();
    }
    function move(e) {
      const rect = dial.getBoundingClientRect();
      const dx = e.clientX - rect.left - rect.width/2;
      const dy = e.clientY - rect.top - rect.height/2;
      if (Math.hypot(dx,dy) < 4) return;
      const theta = (360 + Math.atan2(dx,-dy) * 180 / Math.PI) % 360;
      const step = e.shiftKey ? 15 : 1;
      turn(Math.round(theta / step) * step);
    }
    dial.onpointerdown = e => {
      if (e.button !== 0) return;
      dial.setPointerCapture(e.pointerId);
      move(e);
    };
    dial.onpointermove = e => { if (dial.hasPointerCapture(e.pointerId)) move(e); };
    dial.ondblclick = () => turn(defaults.angle);
    dial.onkeydown = e => {
      const step = e.shiftKey ? 15 : 1;
      const changes = {ArrowLeft:-step,ArrowDown:-step,ArrowRight:step,ArrowUp:step,
        PageDown:-15,PageUp:15,Home:-state.angle,End:360-state.angle};
      if (!Object.hasOwn(changes,e.key)) return;
      e.preventDefault();
      turn(Math.max(0,Math.min(360,state.angle + changes[e.key])));
    };
    function refreshSettings() {
      select("shade");
      $(".angle").hidden = state.shade !== "physical";
      rows.forEach(update => update());
      turn(state.angle);
    }
    $("#reset-canvas").onclick = () => {
      revision++;
      Object.assign(state,defaults);
      note.textContent = "";
      background();
      refreshSettings();
    };
    const fold = $("#fold-panel");
    const body = $("#panel-body");
    function labelDisclosure() {
      fold.setAttribute("aria-expanded",String(!body.hidden));
      fold.setAttribute("aria-label",body.hidden ? tr("Expand canvas settings","展开画布设置") :
        tr("Collapse canvas settings","收起画布设置"));
    }
    fold.onclick = () => {
      body.hidden = !body.hidden;
      labelDisclosure();
    };
    onLanguage(() => {
      labelDisclosure();
      options("wallpaper").forEach(describeSwatch);
      if (note.textContent) note.textContent = importError();
      background();
    });
    refreshSettings();
    // Reserve the complete panel now to keep FAQ and anchor positions stable.
    // Fetch the screenshots and wallpapers only as the canvas approaches.
    const canvasObserver = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      canvasObserver.disconnect();
      canvasReady = true;
      context = mask.getContext("2d");
      light = context.createImageData(mask.width,mask.height);
      background();
      for (const button of $$("[data-image]",panel)) {
        button.style.backgroundImage = 'url("' + button.dataset.image + '")';
      }
      paint();
    }, {rootMargin:"650px 0px"});
    canvasObserver.observe($(".canvas-lab"));
  }
  initCanvas();
  watchCurve = installCurveFallback();
  initEntrances();

  for (const item of $$(".questions details")) {
    const body = $("div", item);
    let motion;
    $("summary", item).addEventListener("click", event => {
      if (reduce.matches) return;
      event.preventDefault();
      const open = !item.open || item.hasAttribute("data-closing");
      const from = body.getBoundingClientRect().height;
      motion?.cancel();
      item.open = true;
      item.toggleAttribute("data-closing", !open);
      motion = body.animate([{height: from + "px"}, {height: (open ? body.scrollHeight : 0) + "px"}],
        {duration: 325, easing: "cubic-bezier(.24,.77,.26,1)"});
      motion.onfinish = () => {
        item.open = open;
        item.removeAttribute("data-closing");
      };
    });
  }
  chooseVideo();
  // A direct link can be placed before the local fonts have finished loading.
  // Correct near misses only, preserving the reader's position elsewhere.
  if (location.hash.startsWith("#demo-")) {
    const hash = location.hash;
    const linked = document.getElementById(hash.slice(1));
    if (linked) window.addEventListener("pageshow", async event => {
      if (event.persisted) return;
      await document.fonts.ready;
      requestAnimationFrame(() => {
        if (location.hash !== hash) return;
        const desired = parseFloat(getComputedStyle(linked).scrollMarginTop) || 0;
        const offset = linked.getBoundingClientRect().top - desired;
        if (window.scrollY < 1 || Math.abs(offset) < 60) linked.scrollIntoView({behavior:"instant"});
      });
    }, {once:true});
  }
})();
