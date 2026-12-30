// `license` is a license text the app must ship, not just name; it lives under static/licenses.
export interface DataSource {
  label: string;
  detail: string;
  license?: string;
}

// Per region so a license naming one city's terms (SFMTA's) stays attached to the map it governs.
export const CITY_SOURCES: Record<string, readonly DataSource[]> = {
  nyc: [
    {
      label: "Tree pollen",
      detail:
        "Pollen per tree after Katz, Morris & Batterman 2020, Pollen production for 13 urban North American tree species; flowering seasons are estimates",
    },
    {
      label: "Wind forecast",
      detail: "Hourly wind forecast · National Weather Service",
    },
    {
      label: "Tree canopy",
      detail: "2017 LiDAR tree canopy · NYC OTI / NYC Parks",
    },
    // CC BY 4.0 makes this credit a license condition, and the map has no attribution control.
    {
      label: "Tree heights",
      detail:
        "Ma et al. 2023, Individual structure mapping over six million trees for New York City (CC BY 4.0)",
    },
    {
      label: "Street trees",
      detail: "NYC Parks Forestry (ForMS) · NYC Open Data",
    },
    {
      label: "Streets",
      detail: "NYC Street Centerline (CSCL) · NYC Open Data",
    },
    {
      label: "Ferries",
      detail: "Staten Island Ferry (NYC DOT) & NYC Ferry GTFS",
    },
    { label: "Transit lines", detail: "MTA subway GTFS" },
    {
      label: "Landmarks",
      detail: "LPC Individual Landmark Sites · NYC Open Data",
    },
    {
      label: "Public art",
      detail: "PDC Outdoor Public Art · NYC Open Data, and OpenStreetMap",
    },
    {
      label: "Historic districts",
      detail: "LPC Historic Districts · NYC Landmarks Preservation Commission",
    },
    {
      label: "Industrial land",
      detail: "MapPLUTO · NYC Department of City Planning",
    },
    {
      label: "Building shade",
      detail: "NYC Building Footprints · NYC Open Data",
    },
    {
      label: "Scaffolding",
      detail:
        "Active Shed Permits · NYC DOB, and Digital Tax Map & condo billing lots · NYC Open Data",
    },
    {
      label: "Commercial streets",
      detail:
        "PLUTO, Dining Out & Open Streets · NYC Open Data, and OpenStreetMap",
    },
  ],
  sf: [
    {
      label: "Tree pollen",
      detail:
        "Pollen per tree after Katz, Morris & Batterman 2020, Pollen production for 13 urban North American tree species; flowering seasons are estimates",
    },
    {
      label: "Wind forecast",
      detail: "Hourly wind forecast · National Weather Service",
    },
    {
      label: "Tree canopy",
      detail:
        "2013 Urban Forest Plan canopy analysis · SF Planning, and the 1 m LiDAR canopy height model for Alameda & Contra Costa · East Bay Regional Parks, CAL FIRE, USGS and Tukman Geospatial",
    },
    {
      label: "Street trees",
      detail:
        "SF Public Works street trees · DataSF, the Oakland Public Tree Inventory, and Berkeley's Arborwell street-tree survey",
    },
    {
      label: "Streets",
      detail:
        "SF Basemap Street Centerlines · DataSF, and Street Centerlines · Alameda County GIS",
    },
    // WETA's ODC-BY is only stated on its developer page; naming WETA is all it asks.
    {
      label: "Ferries",
      detail: "San Francisco Bay Ferry GTFS · WETA (ODC-BY)",
    },
    // CPAD's terms ask for its credit wording verbatim.
    {
      label: "Land & parks",
      detail:
        "Analysis Neighborhoods · DataSF, city limits · Alameda County GIS, protected areas from the California Protected Areas Database (CPAD - www.calands.org). June 2024, and shoreline from US Census TIGER hydrography",
    },
    // SFMTA's feed license requires this wording verbatim on anything derived from it.
    {
      label: "Transit lines",
      detail:
        "BART GTFS; Muni GTFS — reproduced with permission granted by the City and County of San Francisco, under a nonexclusive, limited and revocable license",
    },
    // Oakland's and Berkeley's registers aren't published as data, so these are state designations.
    {
      label: "Landmarks",
      detail:
        "Article 10 landmark sites · SF Planning, and the Built Environment Resource Directory · California Office of Historic Preservation",
    },
    {
      label: "Public art",
      detail:
        "Civic Art Collection, the 1% Art Program inventory and StreetSmArts murals · DataSF, and OpenStreetMap",
    },
    {
      label: "Historic districts",
      detail:
        "Historic Districts · SF Planning, and the Cultural Heritage Survey's areas of primary importance and preservation zoning · City of Oakland",
    },
    {
      label: "Businesses",
      detail:
        "Legacy Business Registry · SF Office of Small Business, filtered to those trading 50+ years",
    },
    {
      label: "Industrial land",
      detail:
        "Land use and PDR zoning · SF Planning via DataSF, assessor parcel use codes · Alameda County GIS, and Existing Land Use 2020 · San Francisco Estuary Institute via MTC",
    },
    // East Bay footprints are Overture's with heights measured here, so both sources are named.
    {
      label: "Building shade",
      detail:
        "Building footprints with LiDAR heights · DataSF, and Overture Maps Foundation footprints (ODbL) with heights measured from the USGS 3DEP 2021 Alameda County LiDAR (public domain)",
    },
    {
      label: "Elevation",
      detail: "USGS 3DEP / NASA WERK 1 m surface models (CC0)",
    },
  ],
  // The city, the county, Olivette, the Garden and Tower Grove Park state no license, so naming them is a courtesy.
  stl: [
    {
      label: "Tree pollen",
      detail:
        "Pollen per tree after Katz, Morris & Batterman 2020, Pollen production for 13 urban North American tree species; flowering seasons are estimates",
    },
    {
      label: "Wind forecast",
      detail: "Hourly wind forecast · National Weather Service",
    },
    {
      label: "Tree canopy",
      detail: "Meter-scale urban land cover for St. Louis · US EPA EnviroAtlas",
    },
    // CC BY 4.0 makes this credit a license condition.
    {
      label: "Tree heights",
      detail:
        "Meta and World Resources Institute, High Resolution Canopy Height Maps (CC BY 4.0)",
    },
    {
      label: "Street trees",
      detail:
        "City trees and the Forest Park tree inventory · City of St. Louis Forestry Division, the street tree inventory · City of Olivette, the plant records of the Missouri Botanical Garden, and the Tower Grove Park tree inventory · Tower Grove Park",
    },
    {
      label: "Streets",
      detail:
        "Streets · City of St. Louis, street centerlines · St. Louis County GIS, and functional class roads · Illinois Department of Transportation",
    },
    {
      label: "Sidewalks",
      detail: "Public sidewalks · Metropolitan St. Louis Sewer District",
    },
    {
      label: "Transit lines",
      detail: "MetroLink GTFS · Metro Transit St. Louis",
    },
    {
      label: "Landmarks",
      detail:
        "City landmarks and National Register sites · City of St. Louis Planning & Urban Design Agency, County Landmarks · St. Louis County, and the National Register of Historic Places · National Park Service",
    },
    {
      label: "Public art",
      detail:
        "Murals · St. Louis Regional Arts Commission via the City of St. Louis, and OpenStreetMap",
    },
    {
      label: "Historic districts",
      detail:
        "Historic Districts · City of St. Louis Planning & Urban Design Agency, and County Landmarks districts and subdivisions · St. Louis County",
    },
    {
      label: "Land",
      detail:
        "City limits · City of St. Louis, municipal boundaries · St. Louis County GIS, and East St. Louis and the rivers from US Census TIGER",
    },
    {
      label: "Building shade",
      detail:
        "Buildings with roof heights · City of St. Louis, and Overture Maps Foundation footprints (ODbL) with heights measured from the USGS 3DEP 2017 St. Louis and 2019 Hicks Dome LiDAR (public domain)",
    },
    {
      label: "Elevation",
      detail: "USGS 3DEP 1 m digital elevation models (public domain)",
    },
  ],
  // The city publishes "as is" and reserves its rights, and DVRPC, PennDOT, New Jersey and PATCO state no license, so naming them is a courtesy.
  phl: [
    {
      label: "Tree pollen",
      detail:
        "Pollen per tree after Katz, Morris & Batterman 2020, Pollen production for 13 urban North American tree species; flowering seasons are estimates",
    },
    {
      label: "Wind forecast",
      detail: "Hourly wind forecast · National Weather Service",
    },
    {
      label: "Tree canopy",
      detail:
        "2018 tree canopy assessment · City of Philadelphia and the University of Vermont Spatial Analysis Lab, and meter-scale urban land cover for Philadelphia · US EPA EnviroAtlas",
    },
    // CC BY 4.0 makes this credit a license condition.
    {
      label: "Tree heights",
      detail:
        "Meta and World Resources Institute, High Resolution Canopy Height Maps (CC BY 4.0)",
    },
    {
      label: "Street trees",
      detail: "2026 tree inventory · Philadelphia Parks & Recreation",
    },
    {
      label: "Streets",
      detail:
        "Street centerlines and curbs · City of Philadelphia, local and state roads · Pennsylvania Department of Transportation, and road centerlines · New Jersey Office of GIS",
    },
    {
      label: "Sidewalks",
      detail:
        "Pedestrian network · Delaware Valley Regional Planning Commission",
    },
    // SEPTA licenses its trip planning data for reuse, but not its logos.
    {
      label: "Transit lines",
      detail: "SEPTA GTFS, and PATCO GTFS · Delaware River Port Authority",
    },
    // CC BY 4.0 makes this credit a license condition too.
    {
      label: "Landmarks",
      detail:
        "National Register of Historic Places · National Park Service (NPS) (CC BY 4.0)",
    },
    {
      label: "Public art",
      detail:
        "Percent for Art and park monuments · City of Philadelphia, and OpenStreetMap",
    },
    {
      label: "Historic districts",
      detail: "Local historic districts · Philadelphia Historical Commission",
    },
    {
      label: "Industrial land",
      detail:
        "2023 land use · Philadelphia City Planning Commission, and 2023 land use · Delaware Valley Regional Planning Commission",
    },
    {
      label: "Commercial streets",
      detail:
        "2023 land use, sidewalk cafes and streeteries · City of Philadelphia, and OpenStreetMap",
    },
    {
      label: "Addresses",
      detail:
        "Address points · City of Philadelphia, and address points · New Jersey Office of GIS",
    },
    {
      label: "Land",
      detail:
        "City limits · City of Philadelphia, and Upper Darby, Camden and the rivers from US Census TIGER",
    },
    {
      label: "Building shade",
      detail:
        "Building footprints with roof heights · City of Philadelphia, 2015 building outlines · Delaware Valley Regional Planning Commission, and Overture Maps Foundation footprints (ODbL) with heights measured from the USGS 3DEP 2015 Delaware Valley LiDAR (public domain)",
    },
    {
      label: "Elevation",
      detail: "USGS 3DEP 1 m digital elevation models (public domain)",
    },
  ],
};

export const SHARED_SOURCES: readonly DataSource[] = [
  // CDLA-Permissive-2.0 asks that its text travel with the data; the index's OSM path names make it ODbL too, credited below.
  {
    label: "Places",
    detail: "Overture Maps Foundation (CDLA-Permissive-2.0)",
    license: "licenses/CDLA-Permissive-2.0.txt",
  },
  {
    label: "Alley & park path names",
    detail: "OpenStreetMap contributors (ODbL)",
  },
  {
    label: "Place listings from Foursquare",
    detail: "© Foursquare Labs, Inc. (Apache-2.0) — NOTICE",
    license: "licenses/foursquare-places-NOTICE.txt",
  },
  {
    label: "Paths & street trees",
    detail: "OpenStreetMap contributors (ODbL)",
  },
  { label: "Highways & rail", detail: "OpenStreetMap contributors (ODbL)" },
  {
    label: "Basemap",
    detail: "Protomaps vector tiles · OpenStreetMap contributors, ODbL",
  },
  {
    label: "Map rendering",
    detail: "MapLibre GL JS (BSD-3-Clause) and Protomaps basemap styles",
  },
  {
    label: "Map lettering",
    detail: "Noto Sans by the Noto Project Authors (SIL OFL 1.1) — license",
    license: "licenses/noto-sans-OFL.txt",
  },
  // Game Icons' CC BY names its author; the MIT and Apache sets ask that their texts be carried.
  {
    label: "Icons",
    detail:
      "Feather, Phosphor, Bootstrap and Flat Color Icons (MIT), Material Design icons (Apache-2.0), Simple Icons (CC0), and Game Icons by Delapouite (CC BY 3.0) — NOTICE",
    license: "licenses/icons-NOTICE.txt",
  },
];
