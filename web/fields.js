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
 * @param {(index: number) => void} options.onMap Someone wants to choose this place on the map.
 * @param {(index: number) => [number, number] | undefined} options.near Suggestions close to this come first.
 */
export function createFields({ list, onPick, onProblem, inside, onMap, near }) {
  const inputs = [$("from"), $("to")];
  const box = $("found");
  const panel = $("panel");
  let names = ["", ""];
  let index = 0;
  /** The suggestions as { act, … }, in the order of the list. */
  let entries = [];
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
    const open = document.activeElement === inputs[index];
    const searching = open && typed !== "" && typed !== names[index];
    const listing = searching && places !== undefined;
    const matches = listing ? find(places, typed, 40, near(index)).filter(({ point }) => inside(point)).slice(0, 7) : [];
    entries = matches.map((place) => ({ name: place.name, about: about(place), act: () => pick(place) }));
    active = matches.length ? 0 : -1;
    // Other ways to choose, for as long as there is nothing better to offer.
    if (open && !matches.length && (listing || !searching)) entries = ways();
    box.replaceChildren(...entries.map(option));
    if (listing && !matches.length) box.prepend(Object.assign(document.createElement("li"), { className: "none", textContent: strings.notFound }));
    box.hidden = !box.children.length;
    panel.classList.toggle("listing", listing);
    for (const input of inputs) input.setAttribute("aria-expanded", !box.hidden && input === inputs[index]);
    mark();
  }

  function about(place) {
    const town = townNear(places, place);
    const kind = strings.kinds[place.kind];
    return town ? fillIn(strings.near, { kind, town }) : kind;
  }

  /** Choosing without a name. */
  function ways() {
    const mine = index;
    const onTheMap = {
      name: strings.pickOnMap,
      act() {
        inputs[mine].blur();
        onMap(mine);
      },
    };
    const here = {
      name: strings.useHere,
      act() {
        inputs[mine].blur();
        locate(mine);
      },
    };
    return navigator.geolocation ? [here, onTheMap] : [onTheMap];
  }

  function option({ name, about, act }, i) {
    const item = Object.assign(document.createElement("li"), { id: `found-${i}`, role: "option" });
    const line = (className, textContent) => Object.assign(document.createElement("span"), { className, textContent });
    item.append(line("name", name));
    if (about) item.append(line("kind", about));
    else item.classList.add("way");
    item.addEventListener("click", act);
    return item;
  }

  function mark() {
    const options = [...box.querySelectorAll("[role=option]")];
    options.forEach((item, i) => item.setAttribute("aria-selected", i === active));
    if (active < 0) return inputs[index].removeAttribute("aria-activedescendant");
    inputs[index].setAttribute("aria-activedescendant", `found-${active}`);
    options[active].scrollIntoView({ block: "nearest" });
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
      if (step && entries.length) {
        event.preventDefault();
        active = active < 0 && step < 0 ? entries.length - 1 : (active + step + entries.length) % entries.length;
        mark();
      }
      if (event.key === "Enter") entries[active]?.act();
      if (event.key === "Escape") input.blur();
    });
  });
  // Pressing a suggestion or the button must not take the focus out of the field first.
  for (const element of [box, $("stop")]) element.addEventListener("mousedown", (event) => event.preventDefault());
  $("stop").addEventListener("click", () => document.activeElement.blur());

  $("here").hidden = !navigator.geolocation;
  $("here").addEventListener("click", () => locate(0));

  function locate(i) {
    $("here").disabled = true;
    const end = (act) => (answer) => {
      $("here").disabled = false;
      act(answer);
    };
    navigator.geolocation.getCurrentPosition(
      end(({ coords }) => {
        const point = [coords.longitude, coords.latitude];
        if (!inside(point)) return onProblem(strings.outside);
        onPick(i, point, strings.here);
      }),
      end(() => onProblem(strings.noLocation)),
      { enableHighAccuracy: true, timeout: 15_000, maximumAge: 60_000 },
    );
  }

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
