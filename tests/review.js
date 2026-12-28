(() => {
  const timer = setInterval(() => {
    const review = Array.from(document.querySelectorAll("article button")).find(
      (b) => b.textContent === "Mark reviewed",
    );
    if (
      review &&
      document.querySelector("article .link")?.textContent ===
        "https://example.org/source"
    ) {
      clearInterval(timer);
      review.click();
    }
  }, 100);
  setTimeout(() => clearInterval(timer), 7000);
})();
