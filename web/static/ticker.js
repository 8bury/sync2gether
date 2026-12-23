let wake = null;

setInterval(() => self.postMessage(0), 200);

self.onmessage = (event) => {
  if (wake !== null) {
    clearTimeout(wake);
    wake = null;
  }
  const delay = Number(event.data);
  if (Number.isFinite(delay) && delay >= 0) {
    wake = setTimeout(() => {
      wake = null;
      self.postMessage(1);
    }, delay);
  }
};
