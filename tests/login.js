(() => {
  const settings = document.querySelector("#preferences");
  if (!settings.open) document.querySelector("#settings").click();
  const timer = setInterval(() => {
    const box = document.querySelector("#login");
    if (!box.disabled) {
      clearInterval(timer);
      box.click();
    }
  }, 50);
  setTimeout(() => clearInterval(timer), 3000);
})();
