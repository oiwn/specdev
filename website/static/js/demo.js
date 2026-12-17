(() => {
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
  const hex = /^#[0-9a-f]{6}$/i;
  const named = /^(?:light-)?(?:black|red|green|yellow|blue|magenta|cyan|gray|white)$|^dark-gray$/;
  // Google Fonts' JetBrains Mono subsets omit U+2500-257F (box drawing) and
  // these single-cell symbols; pin symbols to 1ch and keep box drawing regular
  // so macOS Menlo Bold never falls back to 1em Helvetica Bold.
  const boxChar = /[\u2500-\u257f]/;
  const cellSymbol = /[\u2190\u2192\u25b6\u25b8\u25cf]/;

  function setColor(span, prefix, color) {
    if (hex.test(color)) {
      span.style.setProperty(`--tui-${prefix}`, color);
    } else if (named.test(color)) {
      span.classList.add(`${prefix}-${color}`);
    }
  }

  function splitRun(text, bold) {
    if (!cellSymbol.test(text) && !(bold && boxChar.test(text))) {
      return [[text, ""]];
    }
    const parts = [];
    for (const ch of text) {
      if (cellSymbol.test(ch)) {
        parts.push([ch, "tui-cell"]);
        continue;
      }
      const kind = bold && boxChar.test(ch) ? "tui-box" : "";
      const last = parts[parts.length - 1];
      if (last && last[1] === kind && kind !== "tui-cell") {
        last[0] += ch;
      } else {
        parts.push([ch, kind]);
      }
    }
    return parts;
  }

  function applyStyle(span, style, extra) {
    if (typeof style === "string") {
      for (const token of style.split(/\s+/)) {
        if (/^[bidur]$/.test(token)) {
          if (token === "b" && extra === "tui-box") continue;
          span.classList.add(token);
        }
        if (/^(fg|bg)-/.test(token)) {
          setColor(span, token.slice(0, 2), token.slice(3));
        }
      }
    } else if (style) {
      setColor(span, "fg", style.fg);
      setColor(span, "bg", style.bg);
      if (style.bold && extra !== "tui-box") span.classList.add("b");
    }
    if (extra) span.classList.add(extra);
  }

  function render(frame) {
    const content = document.createElement("span");
    content.className = "tui-grid";
    for (const row of frame.rows) {
      const line = document.createElement("span");
      line.className = "tui-row";
      for (const [text, style] of row) {
        const bold = typeof style === "string"
          ? /(?:^|\s)b(?:\s|$)/.test(style)
          : Boolean(style?.bold);
        for (const [chunk, extra] of splitRun(text, bold)) {
          const span = document.createElement("span");
          span.textContent = chunk;
          applyStyle(span, style, extra);
          line.append(span);
        }
      }
      content.append(line);
    }
    return content;
  }

  function button(label, action) {
    const control = document.createElement("button");
    control.type = "button";
    control.textContent = label;
    control.addEventListener("click", action);
    return control;
  }

  function tuiRenderer(screen, frames, width, lightFrame) {
    const screens = frames.map(render);
    screen.style.setProperty("--cols", width);
    screen.tabIndex = 0;
    return (index) => {
      screen.replaceChildren(screens[index].cloneNode(true));
      screen.setAttribute("aria-label", `specdev tui: ${frames[index].caption}`);
      screen.classList.toggle("tui-light", index + 1 === lightFrame);
    };
  }

  function crewRenderer(screen, events) {
    const panes = Array.from(screen.querySelectorAll("[data-pane]"), (pane) => ({
      element: pane,
      name: pane.dataset.pane,
      status: pane.querySelector(".crew-status"),
      output: pane.querySelector("pre"),
    }));
    const tabs = screen.querySelectorAll("[data-tab]");
    const crew = screen.querySelector(".crew-panes");
    const spec = screen.querySelector(".crew-spec");
    const mailbox = screen.querySelector(".crew-mailbox p");
    let tab = "crew";
    const lines = {};
    const statuses = {};
    const messages = [];

    // Build snapshots so stepping backward and looping restore exactly the same panes.
    const states = events.map((event) => {
      tab = event.tab ?? tab;
      if (event.mailbox) messages.push(event.mailbox);
      return {
        tab,
        mailbox: messages.slice(-2).join("\n") || "No reports yet",
        panes: panes.map(({ name }) => {
          const line = event.lines?.[name];
          if (line) lines[name] = [...(lines[name] ?? []), line].slice(-3);
          statuses[name] = event.status?.[name] ?? statuses[name] ?? "idle";
          return { status: statuses[name], output: (lines[name] ?? []).join("\n") };
        }),
      };
    });

    // Size each pane for its longest line so playback keeps a steady font size.
    panes.forEach(({ name, output }) => {
      const columns = events.reduce((max, event) => {
        const rows = event.lines?.[name]?.split("\n") ?? [];
        return Math.max(max, ...rows.map((row) => row.length));
      }, 1);
      output.style.setProperty("--cols", columns);
    });

    return (index) => {
      const state = states[index];
      for (const tab of tabs) {
        if (tab.dataset.tab === state.tab) tab.setAttribute("aria-current", "true");
        else tab.removeAttribute("aria-current");
      }
      crew.hidden = state.tab !== "crew";
      spec.hidden = state.tab !== "spec";
      panes.forEach(({ element, status, output }, index) => {
        element.dataset.status = state.panes[index].status;
        status.textContent = state.panes[index].status;
        output.textContent = state.panes[index].output;
      });
      mailbox.textContent = state.mailbox;
    };
  }

  async function mount(container) {
    const response = await fetch(container.dataset.demo);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const demo = await response.json();
    const isCrew = demo.type === "crew";
    const still = container.querySelector(isCrew ? ".crew-screen" : "pre.tui");
    const frames = isCrew ? demo.events : demo.frames;
    if (!still || !frames?.length) return;

    const screen = still.cloneNode(isCrew);
    const draw = isCrew
      ? crewRenderer(screen, frames)
      : tuiRenderer(screen, frames, demo.width, Number(container.dataset.lightFrame));
    const caption = document.createElement("p");
    caption.className = "demo-caption";
    const controls = document.createElement("div");
    controls.className = "demo-controls";
    controls.setAttribute("role", "group");
    controls.setAttribute("aria-label", "Demo playback");

    let index = 0;
    let playing = !reducedMotion.matches;
    let hovering = matchMedia("(hover: hover)").matches && container.matches(":hover");
    let timer;

    function show() {
      const { caption: label } = frames[index];
      draw(index);
      caption.textContent = `${index + 1}/${frames.length} · ${label}`;
    }

    function schedule() {
      clearTimeout(timer);
      toggle.textContent = playing ? "Pause" : "Play";
      if (!playing || document.hidden || hovering || container.matches(":focus-within")) return;
      timer = setTimeout(() => {
        index = (index + 1) % frames.length;
        show();
        schedule();
      }, frames[index].hold_ms);
    }

    function step(direction) {
      playing = false;
      index = (index + direction + frames.length) % frames.length;
      show();
      schedule();
    }

    const toggle = button("Play", () => {
      playing = !playing;
      schedule();
    });
    controls.append(button("Previous", () => step(-1)), toggle, button("Next", () => step(1)));
    show();
    still.replaceWith(screen, caption, controls);

    container.addEventListener("pointerenter", (event) => {
      if (event.pointerType === "touch") return;
      hovering = true;
      schedule();
    });
    container.addEventListener("pointerleave", () => {
      hovering = false;
      schedule();
    });
    container.addEventListener("focusin", schedule);
    container.addEventListener("focusout", () => queueMicrotask(schedule));
    document.addEventListener("visibilitychange", schedule);
    reducedMotion.addEventListener("change", (event) => {
      if (event.matches) playing = false;
      schedule();
    });
    schedule();
  }

  document.querySelectorAll("[data-demo]").forEach((container) => {
    mount(container).catch((error) => {
      console.warn("Could not load demo:", container.dataset.demo, error);
    });
  });
})();
