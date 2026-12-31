const { two } = require("./two");
const moment = require("moment");
module.exports = { sum: (a) => a + two, year: () => moment.utc(0).year() };
