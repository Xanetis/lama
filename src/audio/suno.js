// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis
//
// Runs in Suno's own embedded player, before the page's scripts: a remote
// control for the one song on it. Lama says `lama.go(number, seconds)`; the
// answers carry that number. GAIN is filled in by suno.rs.
(() => {
  if (window !== top) return;
  const P = HTMLMediaElement.prototype;
  const volume = Object.getOwnPropertyDescriptor(P, 'volume');
  const time = Object.getOwnPropertyDescriptor(P, 'currentTime');
  const play = P.play, pause = P.pause;
  const say = o => window.chrome.webview.postMessage(JSON.stringify(o));
  let media = null, number = 0, from = 0;
  // Silent until the song stands where it is to start.
  let ready = false;
  // Lama's wish; the page itself starts songs over when they end.
  let run = true;

  const loudness = () => volume.set.call(media, ready ? GAIN : 0);
  const event = (name, f) => media.addEventListener(name, f, true);

  const start = async () => {
    const mine = number;
    ready = false;
    loudness();
    pause.call(media);
    if (!Number.isFinite(media.duration) || !media.duration) {
      await new Promise(done => media.addEventListener('durationchange', done, { once: true }));
    }
    if (mine !== number) return;
    const known = navigator.mediaSession && navigator.mediaSession.metadata;
    say({
      n: mine, is: 'info', page: document.title, duration: media.duration,
      title: known ? known.title : '', artist: known ? known.artist : '',
    });
    const there = Math.min(from, Math.max(media.duration - 0.2, 0));
    if (media.currentTime !== there) {
      await new Promise(done => {
        media.addEventListener('seeked', done, { once: true });
        time.set.call(media, there);
      });
    }
    if (mine !== number) return;
    ready = true;
    loudness();
    if (run) {
      say({ n: number, is: 'sound' });
      play.call(media).catch(e => say({ n: mine, is: 'failed', why: String(e) }));
    }
  };

  const found = m => {
    media = m;
    event('ended', () => { run = false; say({ n: number, is: 'end' }); });
    event('waiting', () => { if (ready) say({ n: number, is: 'gap' }); });
    event('playing', () => { if (ready) say({ n: number, is: 'sound' }); });
    event('error', () => say({ n: number, is: 'failed', why: String(media.error && media.error.message) }));
    start();
  };

  Object.defineProperty(P, 'volume', {
    configurable: true,
    get() { return 1; },
    set(_) { volume.set.call(this, this === media && ready ? GAIN : 0); },
  });
  // Where the song stands is Lama's business: the page would rewind it.
  Object.defineProperty(P, 'currentTime', {
    configurable: true,
    get: time.get,
    set(_) {},
  });
  P.play = function () {
    volume.set.call(this, this === media && ready ? GAIN : 0);
    if (!media) found(this);
    return Promise.resolve();
  };

  window.lama = {
    go(n, seconds) { number = n; from = seconds; run = true; if (media) start(); },
    hold() { run = false; if (media) pause.call(media); },
    on() { run = true; if (media && ready) play.call(media).catch(() => {}); },
  };
  // When the page is the right one already, only this part of the address
  // changes and nothing is loaded.
  const told = () => {
    const m = /^#lama=(\d+),([\d.]+)$/.exec(location.hash);
    if (m) lama.go(+m[1], +m[2]);
  };
  addEventListener('hashchange', told);
  told();
})();
