export async function chooseOption(page, control, label) {
  await control.click()
  await page.getByRole('option', { name: label, exact: true }).click()
}
