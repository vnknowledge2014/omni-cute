// Omni-Cute pinned 3-beat hardware reveal scene built on Taste Skill Stage.
// On phones, reduced motion, no-JS, or failed CDN, .is-rest displays all 3 frames statically.
(() => {
  if (!window.Scenes || !window.Stage) return;

  Scenes["hardware-reveal"] = (root, opts = {}) =>
    Stage.scene(root, {
      hold: opts.hold ?? 3,
      scrub: opts.scrub ?? 0.5,
      beats: 3,
      phone: "rest",
      build(tl, { q }) {
        const frames = q(".hr-frame");
        const caps = q(".hr-cap");
        const count = root.querySelector(".hr-count");
        if (frames.length < 3 || caps.length < 3) return;

        // Beat 0 visible at progress 0; hide inactive frames from hit-test & screen readers
        gsap.set(frames[0], { autoAlpha: 1, scale: 1.0, pointerEvents: "auto" });
        gsap.set(frames[1], { autoAlpha: 0, scale: 1.04, pointerEvents: "none" });
        gsap.set(frames[2], { autoAlpha: 0, scale: 1.04, pointerEvents: "none" });
        gsap.set(caps[0], { autoAlpha: 1, y: 0 });
        gsap.set(caps[1], { autoAlpha: 0, y: 18 });
        gsap.set(caps[2], { autoAlpha: 0, y: 18 });

        // Beat 0 push (0 -> 0.30)
        tl.to(frames[0], { scale: 1.06, duration: 0.30 }, 0.0);

        // Beat 0 -> 1 crossfade (0.27 -> 0.36)
        tl.set(frames[1], { pointerEvents: "auto" }, 0.27);
        tl.to(frames[0], { autoAlpha: 0, duration: 0.09 }, 0.27);
        tl.set(frames[0], { pointerEvents: "none" }, 0.36);
        tl.to(caps[0], { autoAlpha: 0, y: -14, duration: 0.07 }, 0.25);
        tl.to(frames[1], { autoAlpha: 1, scale: 1.0, duration: 0.09 }, 0.27);
        tl.to(caps[1], { autoAlpha: 1, y: 0, duration: 0.08 }, 0.30);
        if (count) tl.call(() => { count.textContent = "2 / 3"; }, null, 0.31);

        // Beat 1 push (0.36 -> 0.64)
        tl.to(frames[1], { scale: 1.06, duration: 0.28 }, 0.36);

        // Beat 1 -> 2 crossfade (0.61 -> 0.70)
        tl.set(frames[2], { pointerEvents: "auto" }, 0.61);
        tl.to(frames[1], { autoAlpha: 0, duration: 0.09 }, 0.61);
        tl.set(frames[1], { pointerEvents: "none" }, 0.70);
        tl.to(caps[1], { autoAlpha: 0, y: -14, duration: 0.07 }, 0.59);
        tl.to(frames[2], { autoAlpha: 1, scale: 1.0, duration: 0.09 }, 0.61);
        tl.to(caps[2], { autoAlpha: 1, y: 0, duration: 0.08 }, 0.64);
        if (count) tl.call(() => { count.textContent = "3 / 3"; }, null, 0.65);

        // Beat 2 push & settle (0.70 -> 1.0)
        tl.to(frames[2], { scale: 1.06, duration: 0.30 }, 0.70);
        if (count) tl.call(() => { count.textContent = "1 / 3"; }, null, 0.01);
      },
      rest() {
        const count = root.querySelector(".hr-count");
        if (count) count.textContent = "1–3";
      },
    });
})();
