let page = "", following = true;
const opened = new Set();
const one = (selector) => document.querySelector(selector);
const store = (path) => "naive:draft:" + path;

// Keep what was written when the phone discards the tab or another session opens.
const save = () => {
  const text = one(".composer textarea")?.value;
  if (!page || text === undefined) return;
  if (text) localStorage.setItem(store(page), text);
  else localStorage.removeItem(store(page));
};
const restore = () => {
  const field = one(".composer textarea");
  if (!field) return;
  field.value = localStorage.getItem(store(page)) ?? "";
  field.dispatchEvent(new Event("input", { bubbles: true }));
};

const settle = () => {
  if (page !== location.pathname) {
    page = location.pathname;
    following = true;
    opened.clear();
    // Topcoat attaches its listeners in this same turn.
    setTimeout(restore);
  }
  // An update removes the attribute that the browser added to an open group.
  for (const id of opened) document.getElementById(id)?.setAttribute("open", "");
  // Follow new text unless the reader scrolled up, like the terminal does.
  const turns = one(".turns");
  if (turns && following) turns.scrollTop = turns.scrollHeight;
};

document.addEventListener("scroll", ({ target }) => {
  if (target === one(".turns")) following = target.scrollHeight - target.scrollTop - target.clientHeight < 60;
}, true);
document.addEventListener("click", ({ target }) => {
  if (target.closest("a")) save();
  const group = target.closest("summary")?.parentElement;
  if (group) opened[group.open ? "delete" : "add"](group.id);
}, true);
document.addEventListener("visibilitychange", save);
addEventListener("pagehide", save);
addEventListener("popstate", save, true);
addEventListener("resize", settle);
new MutationObserver(settle).observe(document, { childList: true, subtree: true, characterData: true });
settle();

// Enter sends with a keyboard. On a phone it starts a new line.
document.addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
  if (!event.target.matches(".composer textarea") || matchMedia("(pointer: coarse)").matches) return;
  event.preventDefault();
  one(".composer .send").click();
});

document.addEventListener("submit", async (event) => {
  const form = event.target, button = form.querySelector("button");
  if (!form.closest(".request")) return;
  event.preventDefault();
  button.disabled = true;
  let reason = "Could not reach Naive";
  try {
    const response = await fetch(form.action, { method: "POST", body: new URLSearchParams(new FormData(form)) });
    if (response.redirected) return location.assign(response.url);
    if (response.ok) reason = await response.text();
  } catch {}
  button.disabled = false;
  form.querySelector(".error").textContent = reason;
});
