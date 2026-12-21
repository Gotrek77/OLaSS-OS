// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
// Hero scene. The two screens are two clipped views of one shared desktop (#desk),
// so a window crosses from one panel to the other as it does on a real extended desktop.
{
  const $ = id => document.getElementById(id);
  const scene = $('scene'), win = $('win'), range = $('pos'), power = $('power');
  const off = $('off'), offText = $('offText');
  const GAP = 96;            // distance between the two panels in the drawing
  const HOME = 150;          // window position on the main screen
  const SPLIT = 452;         // resting position across both screens
  const MIN = +range.min, MAX = +range.max, HOST_MAX = 310, WIN_W = 250;
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  let x = SPLIT, on = true, frame = 0, timers = [];

  // With the old laptop off there is only the main screen to move in.
  const limit = v => on ? v : Math.min(HOST_MAX, v);
  const put = v => {
    x = Math.max(MIN, Math.min(MAX, v));
    win.setAttribute('transform', `translate(${x} 0)`);
    range.value = x;
  };
  const glide = (to, ms = 900) => {
    cancelAnimationFrame(frame);
    if (still) return put(to);
    const from = x, t0 = performance.now();
    const step = t => {
      const k = Math.min(1, Math.max(0, (t - t0) / ms));
      put(from + (to - from) * (1 - (1 - k) ** 3));
      if (k < 1) frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  };

  range.addEventListener('input', () => { cancelAnimationFrame(frame); put(limit(+range.value)); });

  const point = e => new DOMPoint(e.clientX, e.clientY).matrixTransform(scene.getScreenCTM().inverse());
  const overWindow = p => {
    const vx = p.x > 630 ? p.x - GAP : p.x;
    return vx >= x && vx <= x + WIN_W && p.y > 190 && p.y < 370;
  };
  let grab = null;
  scene.addEventListener('pointerdown', e => {
    const p = point(e);
    if (!overWindow(p)) return;
    cancelAnimationFrame(frame);
    grab = { px: p.x, x };
    scene.setPointerCapture(e.pointerId);
    scene.classList.add('drag');
  });
  scene.addEventListener('pointermove', e => { if (grab) put(limit(grab.x + point(e).x - grab.px)); });
  for (const end of ['pointerup', 'pointercancel']) {
    scene.addEventListener(end, () => { grab = null; scene.classList.remove('drag'); });
  }

  // The old laptop's webcam reaches the main one only while the stick is connected.
  const camera = has => {
    for (const id of ['camOn', 'camLink']) $(id).style.display = has ? '' : 'none';
    $('camOff').style.display = has ? 'none' : '';
    $('camLed').style.display = has ? '' : 'none';
  };

  // The real messages of the stick's status screen; the wait is shortened.
  const BOOT = ['Starting…', 'Looking for mydesktop.local…', 'Connecting to mydesktop…'];
  power.addEventListener('click', () => {
    timers.forEach(clearTimeout); timers = [];
    on = !on;
    power.textContent = on ? 'Switch the old laptop off' : 'Switch the old laptop on';
    off.style.display = '';
    $('led').setAttribute('fill', on ? '#ffc72e' : '#6d6475');
    camera(false);
    offText.textContent = '';
    if (!on) return glide(HOME, 700);
    BOOT.forEach((m, i) => timers.push(setTimeout(() => { offText.textContent = m; }, i * 900)));
    timers.push(setTimeout(() => { off.style.display = 'none'; camera(true); glide(SPLIT); }, BOOT.length * 900));
  });

  if (!still) { put(HOME); setTimeout(() => glide(SPLIT, 1700), 500); }

  for (const b of document.querySelectorAll('.cmd button')) {
    b.addEventListener('click', async () => {
      const pre = b.parentElement.querySelector('pre');
      try { await navigator.clipboard.writeText(pre.textContent.trim()); b.textContent = 'Copied'; }
      catch { getSelection().selectAllChildren(pre); b.textContent = 'Selected'; }
      setTimeout(() => { b.textContent = 'Copy'; }, 1600);
    });
  }
}
