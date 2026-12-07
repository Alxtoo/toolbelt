/** Svelte action: progressive blur edges for a scroll container (styles: .edges in app.css). Where more content is
 * scrolled off (top / bottom), that edge blurs it, deeper towards the edge. Pure CSS once placed: the action only
 * flips two attributes on scroll / resize / content change, nothing runs while the list is still.
 * The overlay is a sibling over the scroller (absolutely positioned, ignored by flex/grid layout), so the scroller's
 * own layout and the parent's flow stay as they were. */
export function edges(el: HTMLElement) {
  const parent = el.parentElement!;
  if (getComputedStyle(parent).position === 'static') parent.style.position = 'relative';
  const fx = document.createElement('div');
  fx.className = 'edges';
  fx.setAttribute('aria-hidden', 'true');
  fx.innerHTML = '<div class="edge top"><i></i><i></i><i></i></div><div class="edge bottom"><i></i><i></i><i></i></div>';
  el.after(fx);

  const update = () => {
    fx.toggleAttribute('data-top', el.scrollTop > 1);
    fx.toggleAttribute('data-bottom', el.scrollTop + el.clientHeight < el.scrollHeight - 1);
  };
  const place = () => {
    // clientWidth leaves the scrollbar out of the overlay.
    Object.assign(fx.style, { left: `${el.offsetLeft}px`, top: `${el.offsetTop}px`, width: `${el.clientWidth}px`, height: `${el.clientHeight}px` });
    update();
  };
  place();
  el.addEventListener('scroll', update, { passive: true });
  const ro = new ResizeObserver(place);
  ro.observe(el);
  ro.observe(parent);
  const mo = new MutationObserver(update); // rows added / removed change what is scrolled off
  mo.observe(el, { childList: true, subtree: true });
  return {
    destroy() {
      el.removeEventListener('scroll', update);
      ro.disconnect();
      mo.disconnect();
      fx.remove();
    },
  };
}
