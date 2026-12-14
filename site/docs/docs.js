const nav = document.querySelector("nav");
const menu = document.querySelector(".menu");
const search = document.querySelector("#find");
const links = [...nav.querySelectorAll("a")];
const chapters = links.map(a => document.querySelector(a.hash));
document.documentElement.classList.add("js");
function toggle(open) {
  menu.setAttribute("aria-expanded", String(open));
  nav.classList.toggle("open", open);
}
menu.onclick = () => toggle(!nav.classList.contains("open"));
links.forEach(link => link.onclick = () => toggle(false));
search.oninput = () => {
  const query = search.value.trim().toLowerCase();
  let count = 0;
  links.forEach((link, index) => {
    link.hidden = !(link.textContent + " " + chapters[index].textContent).toLowerCase().includes(query);
    if (!link.hidden) count++;
  });
  nav.querySelectorAll("p").forEach(title => title.hidden = !!query);
  document.querySelector("#matches").textContent = query ? count + " matching chapters" : "";
};
function highlight() {
  const index = chapters.reduce((i,chapter,n) => chapter.getBoundingClientRect().top < 195 ? n : i,0);
  links.forEach((link,n) => n === index ? link.setAttribute("aria-current","location") : link.removeAttribute("aria-current"));
}
addEventListener("scroll",highlight,{passive:true});
highlight();
const dialog = document.querySelector("dialog");
dialog.querySelector("button").onclick = () => dialog.close();
document.querySelectorAll("figure img").forEach(image => {
  const button = document.createElement("button");
  button.setAttribute("aria-label","Enlarge " + image.alt);
  image.replaceWith(button);
  button.append(image);
  button.onclick = () => {
    const full = dialog.querySelector("img");
    full.src = image.src;
    full.alt = image.alt;
    dialog.querySelector("p").textContent = image.closest("figure").querySelector("figcaption").textContent;
    dialog.showModal();
  };
});
document.querySelectorAll("pre code").forEach(code => {
  const button = document.createElement("button");
  code.before(button);
  button.textContent = "Copy";
  button.onclick = async () => {
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = "Copied";
    } catch {
      window.getSelection().selectAllChildren(code);
      button.textContent = "Selected · use Copy";
    }
    setTimeout(() => button.textContent = "Copy",2500);
  };
});
