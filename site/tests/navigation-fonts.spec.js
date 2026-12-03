import {expect,test} from '@playwright/test';

// [SITE-NAV-FONTS] Navigation icons must render without a third-party font service.
const MATERIAL_SYMBOLS_FAMILY='Material Symbols Outlined';
const FONT_SERVICE_ROUTES=['https://fonts.googleapis.com/**','https://fonts.gstatic.com/**'];

/** Opens the docs with every Google Fonts request refused, so only fonts this site ships can load. */
async function openDocsWithoutFontServices(page) {
  for(const route of FONT_SERVICE_ROUTES) await page.route(route,route=>route.abort());
  await page.goto('/docs/',{waitUntil:'domcontentloaded'});
}

/** How many faces of `family` the document loaded, or 0 when the browser refuses the request. */
function loadedFontCount(page,family) {
  return page.evaluate(async family=>{
    try {return (await document.fonts.load(`16px "${family}"`)).length;}
    catch {return 0;}
  },family);
}

test('navigation icons load when external font services are unavailable',async({page})=>{
  await openDocsWithoutFontServices(page);
  expect(await loadedFontCount(page,MATERIAL_SYMBOLS_FAMILY)).toBeGreaterThan(0);
  await expect(page.getByRole('navigation',{name:'Documentation'}).getByRole('link',{name:'Getting Started'})).toBeVisible();
});

test('reading and code fonts load without external font services',async({page})=>{
  await openDocsWithoutFontServices(page);
  for(const family of ['Inter','JetBrains Mono']) {
    const loaded=await loadedFontCount(page,family);
    expect(loaded,`${family} is delivered by the website`).toBeGreaterThan(0);
  }
});

const ICON_SIZE=24;
async function publishedIconNames(page) {
  return page.evaluate(async()=>{
    const parse=(text,type)=>new DOMParser().parseFromString(text,type);
    const sitemap=parse(await (await fetch('/sitemap.xml')).text(),'application/xml');
    const routes=[...sitemap.querySelectorAll('loc')].map(node=>new URL(node.textContent).pathname);
    const names=new Set();
    for(const route of routes) {
      const document=parse(await (await fetch(route)).text(),'text/html');
      for(const icon of document.querySelectorAll('.material-symbols-outlined')) names.add(icon.textContent.trim());
    }
    return [...names];
  });
}

test('every published navigation icon retains its ligature after subsetting',async({page})=>{
  await page.goto('/docs/');
  const names=await publishedIconNames(page);
  expect(names.length).toBeGreaterThan(0);
  const widths=await page.evaluate(async({names,size})=>{
    await document.fonts.load(`${size}px "Material Symbols Outlined"`);
    const context=document.createElement('canvas').getContext('2d');
    context.font=`${size}px "Material Symbols Outlined"`;
    return names.map(name=>({name,width:context.measureText(name).width}));
  },{names,size:ICON_SIZE});
  for(const {name,width} of widths) expect(width,name).toBeCloseTo(ICON_SIZE);
});
