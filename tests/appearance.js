(() => {
  const appearance = document.querySelector("#appearance");
  appearance.value = "dark";
  appearance.dispatchEvent(new Event("change"));
})();
