// The two fields for the start and the destination, with suggestions while typing.

import { find, readPlaces, townNear } from "./search.js";
import { say as fillIn, strings } from "./strings.js";

const $ = (id) => document.getElementById(id);

/**
 * @param {object} options
 * @param {string} options.list Address of the list of places.
 * @param {(index: number, point: [number, number], name: string) => void} options.onPick
 * @param {(text: string) => void} options.onProblem
 * @param {(point: [number, number]) => boolean} options.inside Whether the map covers a place.
 */
export function createFields({ list, onPick, onProblem, inside }) {
  const inputs = [$("from"), $("to")];
  const box = $("found");
  const panel = $("panel");
  let names = ["", ""];
  let index = 0;
  let matches = [];
  let active = -1;
  let places;
  let loading;

  function load() {
    loading ??= fetch(list)
      .then((response) => (response.ok ? response.text() : Promise.reject(new Error(`HTTP ${response.status}`))))
      .then((text) => (places = readPlaces(text)))
      .catch((error) => {
        // The next key press tries again.
        loading = undefined;
        console.warn(error);
        onProblem(strings.noNames);
      });
    return loading;
  }

  function draw() {
    const typed = inputs[index].value.trim();
    const listing = places !== undefined && typed !== "" && document.activeElement === inputs[index] && typed !== names[index];
    matches = listing ? find(places, typed, 40).filter(({ point }) => inside(point)).slice(0, 7) : [];
    active = matches.length ? 0 : -1;
    box.replaceChildren(...matches.map(option));
    if (listing && !matches.length) box.append(Object.assign(document.createElement("li"), { className: "none", textContent: strings.notFound }));
    box.hidden = !listing;
    panel.classList.toggle("listing", listing);
    for (const input of inputs) input.setAttribute("aria-expanded", listing && input === inputs[index]);
    mark();
  }

  function option(place, i) {
    const item = Object.assign(document.createElement("li"), { id: `found-${i}`, role: "option" });
    const town = townNear(places, place);
    const line = (className, textContent) => Object.assign(document.createElement("span"), { className, textContent });
    const kind = strings.kinds[place.kind];
    item.append(line("name", place.name), line("kind", town ? fillIn(strings.near, { kind, town }) : kind));
    item.addEventListener("click", () => pick(place));
    return item;
  }

  function mark() {
    [...box.children].forEach((item, i) => item.setAttribute("aria-selected", i === active));
    if (active < 0) return inputs[index].removeAttribute("aria-activedescendant");
    inputs[index].setAttribute("aria-activedescendant", `found-${active}`);
    box.children[active].scrollIntoView({ block: "nearest" });
  }

  function pick({ point, name }) {
    const mine = index;
    names[mine] = inputs[mine].value = name;
    const other = inputs[1 - mine];
    // Go on to the field that is still empty.
    if (other.value) inputs[mine].blur();
    else other.focus();
    onPick(mine, point, name);
  }

  inputs.forEach((input, i) => {
    input.addEventListener("focus", () => {
      index = i;
      load();
      panel.classList.add("searching");
      input.select();
      draw();
    });
    input.addEventListener("blur", () => {
      input.value = names[i];
      input.setAttribute("aria-expanded", false);
      input.removeAttribute("aria-activedescendant");
      box.hidden = true;
      panel.classList.remove("searching", "listing");
    });
    input.addEventListener("input", async () => {
      await load();
      draw();
    });
    input.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
      if (step && matches.length) {
        event.preventDefault();
        active = (active + step + matches.length) % matches.length;
        mark();
      }
      if (event.key === "Enter" && matches[active]) pick(matches[active]);
      if (event.key === "Escape") input.blur();
    });
  });
  // Pressing a suggestion or the button must not take the focus out of the field first.
  for (const element of [box, $("stop")]) element.addEventListener("mousedown", (event) => event.preventDefault());
  $("stop").addEventListener("click", () => document.activeElement.blur());

  $("here").hidden = !navigator.geolocation;
  $("here").addEventListener("click", () => {
    $("here").disabled = true;
    const end = (act) => (answer) => {
      $("here").disabled = false;
      act(answer);
    };
    navigator.geolocation.getCurrentPosition(
      end(({ coords }) => {
        const point = [coords.longitude, coords.latitude];
        if (!inside(point)) return onProblem(strings.outside);
        onPick(0, point, strings.here);
      }),
      end(() => onProblem(strings.noLocation)),
      { enableHighAccuracy: true, timeout: 15_000, maximumAge: 60_000 },
    );
  });

  return {
    /** Shows what is chosen now. */
    show(chosen) {
      names = chosen.map((name) => name ?? "");
      inputs.forEach((input, i) => {
        if (document.activeElement !== input) input.value = names[i];
      });
    },
    edit(i) {
      inputs[i].focus();
    },
  };
}
